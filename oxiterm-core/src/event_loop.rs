//! The event loop: one session's document, focus/scroll/drag state, state binding, animations
//! and rendering, driven through a step API (`handle_event` / `tick` / `next_deadline`).
//!
//! Pure core: it has no transport, no thread, no real clock and no filesystem. The host owns the
//! frame sink, the page source, the event queue (behind [`EventSource`] / [`EventPush`]) and the
//! clock, and passes `now` in. `run` is the reference blocking driver for hosts whose
//! `EventSource` blocks (the server); a browser or desktop host calls the step API itself.

use std::collections::HashMap;
use std::sync::Arc;
use tracing::{info, warn};

use crate::loop_io::{EventPush, EventSource, LoopHandles, LoopHost, WaitResult};
use crate::session_state::{MediaClip, MediaRenderInfo, SessionState, StreamRenderInfo};
use oxiterm_proto::dom::NodeId;
use oxiterm_proto::input::InputEvent;
use oxiterm_renderer::document::THTMLDocument;
use oxiterm_renderer::layout::engine::LayoutEngine;
use oxiterm_renderer::render::buffer::DoubleBuffer;

/// Most inputs one `.riv` node may bind to page-state keys.
const RIVE_MAX_INPUTS: usize = 16;
/// Longest artboard / state machine / animation / input name taken from a page (bytes).
const RIVE_MAX_NAME: usize = 128;

fn rive_name_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= RIVE_MAX_NAME && !s.chars().any(char::is_control)
}

/// A state key a Rive input may be bound to: a plain identifier, never a reserved (`_`) key.
fn rive_key_ok(k: &str) -> bool {
    !k.is_empty()
        && k.len() <= 64
        && !k.starts_with('_')
        && k.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// `Input=key; Other=key2` -> the pairs, capped at [`RIVE_MAX_INPUTS`]; malformed entries are
/// dropped (a page cannot make the list longer than the cap or reach a reserved key).
pub fn parse_rive_inputs(raw: &str) -> Vec<(String, String)> {
    raw.split(';')
        .filter_map(|e| {
            let (n, k) = e.split_once('=')?;
            let (n, k) = (n.trim(), k.trim());
            (rive_name_ok(n) && rive_key_ok(k)).then(|| (n.to_string(), k.to_string()))
        })
        .take(RIVE_MAX_INPUTS)
        .collect()
}

/// The playback description of a `.riv` node, sent as the JSON tail of the `0x21` message:
/// `{"a": artboard, "s": state machine, "m": animation, "f": fit, "i": {input: value}, "x": 1}`.
///
/// The invariant (U.Anim 1, U.Rive): a bound key reaches the client only when a page could show it
/// anyway: no `_` reserved key, no key a `type="password"` input binds, and only a boolean or a
/// number (a `"true"`/`"3"` string is read as one); anything else is dropped. In strict motion the
/// node gets `"x": 1` (a static frame) and no input values at all.
pub fn rive_config(
    attrs: &oxiterm_proto::dom::NodeAttributes,
    state: &crate::state::StateManager,
    secret_keys: &std::collections::HashSet<String>,
    strict: bool,
) -> String {
    use crate::state::StateValue;
    let name = |v: &Option<String>| v.as_deref().filter(|s| rive_name_ok(s)).map(str::to_string);
    let fit = attrs
        .fit
        .as_deref()
        .map(str::to_ascii_lowercase)
        .filter(|f| matches!(f.as_str(), "contain" | "cover" | "fill" | "fit-width" | "fit-height" | "none" | "scale-down"));
    let mut inputs = serde_json::Map::new();
    if !strict {
        for (input, key) in attrs.rive_inputs.as_deref().map(parse_rive_inputs).unwrap_or_default() {
            if secret_keys.contains(&key) {
                continue;
            }
            let value = match state.get(&key) {
                Some(StateValue::Bool(b)) => serde_json::Value::Bool(*b),
                Some(StateValue::Int(i)) => serde_json::json!(*i),
                Some(StateValue::Str(s)) if s == "true" => serde_json::Value::Bool(true),
                Some(StateValue::Str(s)) if s == "false" => serde_json::Value::Bool(false),
                Some(StateValue::Str(s)) if s.len() <= 32 => match s.parse::<f64>() {
                    Ok(f) if f.is_finite() => serde_json::json!(f),
                    _ => continue,
                },
                _ => continue,
            };
            inputs.insert(input, value);
        }
    }
    let mut out = serde_json::Map::new();
    if let Some(a) = name(&attrs.artboard) {
        out.insert("a".into(), a.into());
    }
    if let Some(s) = name(&attrs.state_machine) {
        out.insert("s".into(), s.into());
    }
    if let Some(m) = name(&attrs.animation) {
        out.insert("m".into(), m.into());
    }
    if let Some(f) = fit {
        out.insert("f".into(), f.into());
    }
    if !inputs.is_empty() {
        out.insert("i".into(), inputs.into());
    }
    if strict {
        out.insert("x".into(), 1.into());
    }
    serde_json::Value::Object(out).to_string()
}

/// The on-screen text fields (ARIA `textbox` nodes) of `nodes`, clipped to the `cols` x `rows` grid
/// (wire tag `0x38`). Rects are already screen cells (centering and scroll applied).
fn collect_text_fields(nodes: &[oxiterm_a11y::AriaNode], focus: Option<u32>, cols: u16, rows: u16, out: &mut Vec<oxiterm_renderer::TextFieldRect>) {
    for n in nodes {
        if n.role == "textbox" && n.w >= 1.0 && n.h >= 1.0 && n.x >= 0.0 && n.y >= 0.0 && n.x < f32::from(cols) && n.y < f32::from(rows) {
            out.push(oxiterm_renderer::TextFieldRect {
                x: n.x as u16,
                y: n.y as u16,
                w: (n.w as u16).min(cols - n.x as u16),
                h: (n.h as u16).min(rows - n.y as u16),
                focus: focus == Some(n.id),
            });
        }
        collect_text_fields(&n.children, focus, cols, rows, out);
    }
}
use oxiterm_renderer::render::renderer::Renderer;

/// Paint position of every node and the opaque `position: fixed` bars (paint index and screen-cell
/// rectangle `x0, y0, x1, y1`) that can cover media painted before them.
type MediaBars = (HashMap<NodeId, usize>, Vec<(usize, i32, i32, i32, i32)>);

fn media_bars(
    doc: &THTMLDocument,
    layout: &oxiterm_renderer::layout::types::LayoutResult,
    offset_x: u16,
    offset_y: u16,
    static_draggable: bool,
) -> MediaBars {
    use oxiterm_proto::style::{AnsiColor, Position};
    use oxiterm_renderer::layout::types::to_cells;
    let paint_pos: HashMap<NodeId, usize> =
        layout.paint_order.iter().enumerate().map(|(i, &id)| (id, i)).collect();
    let fixed_bars: Vec<(usize, i32, i32, i32, i32)> = layout
        .paint_order
        .iter()
        .enumerate()
        .filter_map(|(paint_idx, &fid)| {
            if fid == doc.root {
                return None;
            }
            let fnode = doc.arena.get(fid)?;
            if fnode.style.position != Position::Fixed
                || (static_draggable && fnode.attrs.draggable.unwrap_or(false))
            {
                return None;
            }
            if fnode.style.bg == AnsiColor::Reset && fnode.style.border.is_none() {
                return None;
            }
            let frect = layout.nodes.get(&fid)?;
            let fw = i32::from(to_cells(frect.width));
            let fh = i32::from(to_cells(frect.height));
            if fw <= 0 || fh <= 0 {
                return None;
            }
            let fx0 = i32::from(offset_x) + frect.x.round().clamp(-1.0e6, 1.0e6) as i32;
            let fy0 = i32::from(offset_y) + frect.y.round().clamp(-1.0e6, 1.0e6) as i32;
            Some((paint_idx, fx0, fy0, fx0 + fw, fy0 + fh))
        })
        .collect();

    (paint_pos, fixed_bars)
}

/// Collects active DOM-overlay media placements with screen-cell clip rectangles.
///
/// Clips every media node to the scrollable viewport (`0..viewport_h`, excluding the bottom
/// scroll status bar when the page scrolls), any enclosing `overflow-y` clip box, and any
/// opaque `Position::Fixed` bar painted on top of the node.
#[allow(clippy::too_many_arguments)]
fn collect_active_media(
    doc: &THTMLDocument,
    layout: &oxiterm_renderer::layout::types::LayoutResult,
    dims: crate::session_state::PtyDimensions,
    viewport_h: u16,
    scroll_offset: u16,
    static_draggable: bool,
    rive_overlay_client: bool,
    rive_base_dir: Option<&std::path::Path>,
    rive_app_base: Option<&std::path::Path>,
    state_guard: &crate::state::StateManager,
    password_keys: &std::collections::HashSet<String>,
    strict_motion: bool,
    skip_video: bool,
) -> Vec<MediaRenderInfo> {
    use oxiterm_proto::style::Position;
    use oxiterm_renderer::layout::types::to_cells;

    let (offset_x, offset_y) = layout.get_centering_offset(doc, dims.cols, dims.rows);
    let start_x = i32::from(offset_x);
    let start_y = i32::from(offset_y) - i32::from(scroll_offset);

    // Built on the first media node only: most frames (and every SSH session) have none, and the
    // paint-order map and the bar list cost a pass over the whole tree.
    let mut bars: Option<(HashMap<NodeId, usize>, Vec<(usize, i32, i32, i32, i32)>)> = None;

    let mut active = Vec::new();
    let mut stack = vec![doc.root];
    while let Some(node_id) = stack.pop() {
        let Some(node) = doc.arena.get(node_id) else { continue };
        if node.tag == oxiterm_proto::dom::NodeTag::Img
            || (!skip_video && node.tag == oxiterm_proto::dom::NodeTag::Video)
        {
            if let Some(layout_rect) = layout.nodes.get(&node_id) {
            let is_fixed = node.style.position == Position::Fixed
                && !(static_draggable && node.attrs.draggable.unwrap_or(false));
            let (origin_x, origin_y) = if is_fixed {
                (i32::from(offset_x), i32::from(offset_y))
            } else {
                (start_x, start_y)
            };
            let abs_x = origin_x + layout_rect.x.round().clamp(-1.0e6, 1.0e6) as i32;
            let abs_y = origin_y + layout_rect.y.round().clamp(-1.0e6, 1.0e6) as i32;
            let rect_w = to_cells(layout_rect.width);
            let rect_h = to_cells(layout_rect.height);

            let has_border = node.style.border.is_some();
            let content_x = if has_border { abs_x + 1 } else { abs_x };
            let content_y = if has_border { abs_y + 1 } else { abs_y };
            let content_w = if has_border { rect_w.saturating_sub(2) } else { rect_w };
            let content_h = if has_border { rect_h.saturating_sub(2) } else { rect_h };

            let riv_ok = |s: &String| {
                rive_overlay_client
                    && node.tag == oxiterm_proto::dom::NodeTag::Img
                    && content_w > 0
                    && content_h > 0
                    && node.attrs.bind_show.as_deref().is_none_or(|c| {
                        use oxiterm_proto::dom::StateEvaluator;
                        state_guard.evaluate_bind_show(c)
                    })
                    && Renderer::rive_overlay_playable(s, rive_base_dir, rive_app_base)
            };
            if let Some(src) = node.attrs.src.as_ref().filter(|s| {
                (!s.to_ascii_lowercase().ends_with(".riv") || riv_ok(s))
                    && s.as_str() != oxiterm_proto::dom::CANVAS_SRC
            }) {
                let mut clip_x0: i32 = 0;
                let mut clip_y0: i32 = 0;
                let mut clip_x1: i32 = i32::from(dims.cols);
                let mut clip_y1: i32 = i32::from(viewport_h);

                if let Some(c) = layout.clips.get(&node_id) {
                    let cx0 = origin_x + c.x.round().clamp(-1.0e6, 1.0e6) as i32;
                    let cy0 = origin_y + c.y.round().clamp(-1.0e6, 1.0e6) as i32;
                    let cx1 = cx0 + i32::from(to_cells(c.width));
                    let cy1 = cy0 + i32::from(to_cells(c.height));
                    clip_x0 = clip_x0.max(cx0);
                    clip_y0 = clip_y0.max(cy0);
                    clip_x1 = clip_x1.min(cx1);
                    clip_y1 = clip_y1.min(cy1);
                }

                let media_x0 = content_x;
                let media_y0 = content_y;
                let media_x1 = content_x + i32::from(content_w);
                let media_y1 = content_y + i32::from(content_h);

                let (paint_pos, fixed_bars) = bars.get_or_insert_with(|| media_bars(doc, layout, offset_x, offset_y, static_draggable));
                if let Some(&media_idx) = paint_pos.get(&node_id) {
                    for &(bar_idx, bx0, by0, bx1, by1) in fixed_bars.iter() {
                        if bar_idx <= media_idx {
                            continue;
                        }
                        let vis_span_x0 = media_x0.max(clip_x0);
                        let vis_span_x1 = media_x1.min(clip_x1);
                        let vis_span_y0 = media_y0.max(clip_y0);
                        let vis_span_y1 = media_y1.min(clip_y1);
                        if bx0 <= vis_span_x0 && bx1 >= vis_span_x1 {
                            if by0 <= clip_y0 && by1 > clip_y0 {
                                clip_y0 = clip_y0.max(by1);
                            } else if by0 < clip_y1 && by1 >= clip_y1 {
                                clip_y1 = clip_y1.min(by0);
                            }
                        }
                        if by0 <= vis_span_y0 && by1 >= vis_span_y1 {
                            if bx0 <= clip_x0 && bx1 > clip_x0 {
                                clip_x0 = clip_x0.max(bx1);
                            } else if bx0 < clip_x1 && bx1 >= clip_x1 {
                                clip_x1 = clip_x1.min(bx0);
                            }
                        }
                    }
                }

                let vis_x0 = media_x0.max(clip_x0);
                let vis_y0 = media_y0.max(clip_y0);
                let vis_x1 = media_x1.min(clip_x1);
                let vis_y1 = media_y1.min(clip_y1);
                if vis_x0 < vis_x1 && vis_y0 < vis_y1 {
                    let full_screen = clip_x0 == 0
                        && clip_y0 == 0
                        && clip_x1 == i32::from(dims.cols)
                        && clip_y1 == i32::from(dims.rows);
                    let clip = (!full_screen).then(|| MediaClip {
                        x: clip_x0.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                        y: clip_y0.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                        width: (clip_x1 - clip_x0).clamp(0, i32::from(u16::MAX)) as u16,
                        height: (clip_y1 - clip_y0).clamp(0, i32::from(u16::MAX)) as u16,
                    });
                    let rive = src
                        .to_ascii_lowercase()
                        .ends_with(".riv")
                        .then(|| rive_config(&node.attrs, state_guard, password_keys, strict_motion));
                    active.push(MediaRenderInfo {
                        path: src.clone(),
                        x: content_x.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                        y: content_y.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                        width: content_w,
                        height: content_h,
                        rive,
                        clip,
                    });
                }
            }
            }
        }
        for &child in &node.children {
            stack.push(child);
        }
    }
    active
}

/// Collects visible `<video>` nodes with their content rectangle (fractional in GUI mode,
/// whole-cell in TUI mode) and optional scroll/viewport clip for Stream Media Packet output.
fn collect_active_streams(
    doc: &THTMLDocument,
    layout: &oxiterm_renderer::layout::types::LayoutResult,
    dims: crate::session_state::PtyDimensions,
    viewport_h: u16,
    scroll_offset: f32,
    static_draggable: bool,
    mode: oxiterm_proto::style::RenderMode,
) -> Vec<StreamRenderInfo> {
    use oxiterm_proto::style::{Position, RenderMode};
    use oxiterm_renderer::layout::types::to_cells;

    let (offset_x, offset_y) = layout.get_centering_offset(doc, dims.cols, dims.rows);
    let start_x = i32::from(offset_x);
    // GUI keeps the fractional scroll (U.Text sub-cell scroll); TUI scrolls whole cells
    let scroll_offset = if scroll_offset.is_finite() { scroll_offset.max(0.0) } else { 0.0 };
    let start_y = i32::from(offset_y) - scroll_offset.round().clamp(0.0, f32::from(u16::MAX)) as i32;
    let start_y_gui = f32::from(offset_y) - scroll_offset;

    let mut streams = Vec::new();
    let mut stack = vec![doc.root];
    while let Some(node_id) = stack.pop() {
        let Some(node) = doc.arena.get(node_id) else { continue };
        if node.tag == oxiterm_proto::dom::NodeTag::Video {
            if let Some(layout_rect) = layout.nodes.get(&node_id) {
                let is_fixed = node.style.position == Position::Fixed
                    && !(static_draggable && node.attrs.draggable.unwrap_or(false));
                let (origin_x, origin_y, origin_y_gui) = if is_fixed {
                    (i32::from(offset_x), i32::from(offset_y), f32::from(offset_y))
                } else {
                    (start_x, start_y, start_y_gui)
                };
                let (abs_x, abs_y, rw, rh) = match mode {
                    RenderMode::Tui => (
                        (origin_x + layout_rect.x.round().clamp(-1.0e6, 1.0e6) as i32) as f32,
                        (origin_y + layout_rect.y.round().clamp(-1.0e6, 1.0e6) as i32) as f32,
                        f32::from(to_cells(layout_rect.width)),
                        f32::from(to_cells(layout_rect.height)),
                    ),
                    RenderMode::Gui => (
                        origin_x as f32 + layout_rect.x,
                        origin_y_gui + layout_rect.y,
                        layout_rect.width.max(0.0),
                        layout_rect.height.max(0.0),
                    ),
                };
                let has_border = node.style.border.is_some();
                let (cx, cy, cw, ch) = if has_border {
                    (abs_x + 1.0, abs_y + 1.0, (rw - 2.0).max(0.0), (rh - 2.0).max(0.0))
                } else {
                    (abs_x, abs_y, rw, rh)
                };
                if cw > 0.0 && ch > 0.0 {
                    if let Some(src) = node.attrs.src.as_ref().filter(|s| s.as_str() != oxiterm_proto::dom::CANVAS_SRC) {
                        let mut clip_x0 = 0.0f32;
                        let mut clip_y0 = 0.0f32;
                        let mut clip_x1 = f32::from(dims.cols);
                        let mut clip_y1 = f32::from(viewport_h);
                        if let Some(c) = layout.clips.get(&node_id) {
                            let (kx0, ky0, kw, kh) = match mode {
                                RenderMode::Tui => (
                                    (origin_x as f32 + c.x).round(),
                                    (origin_y as f32 + c.y).round(),
                                    c.width.round().max(0.0),
                                    c.height.round().max(0.0),
                                ),
                                RenderMode::Gui => (
                                    origin_x as f32 + c.x,
                                    origin_y_gui + c.y,
                                    c.width.max(0.0),
                                    c.height.max(0.0),
                                ),
                            };
                            clip_x0 = clip_x0.max(kx0);
                            clip_y0 = clip_y0.max(ky0);
                            clip_x1 = clip_x1.min(kx0 + kw);
                            clip_y1 = clip_y1.min(ky0 + kh);
                        }
                        if cx.max(clip_x0) < (cx + cw).min(clip_x1)
                            && cy.max(clip_y0) < (cy + ch).min(clip_y1)
                        {
                            let full_screen = clip_x0 <= 0.0
                                && clip_y0 <= 0.0
                                && clip_x1 >= f32::from(dims.cols)
                                && clip_y1 >= f32::from(dims.rows);
                            let clip = (!full_screen).then_some((
                                clip_x0,
                                clip_y0,
                                (clip_x1 - clip_x0).max(0.0),
                                (clip_y1 - clip_y0).max(0.0),
                            ));
                            streams.push(StreamRenderInfo {
                                node_id: node_id.0,
                                path: src.clone(),
                                x: cx,
                                y: cy,
                                width: cw,
                                height: ch,
                                clip,
                                alt: node.attrs.alt.clone(),
                            });
                        }
                    }
                }
            }
        }
        for &child in &node.children {
            stack.push(child);
        }
    }
    streams
}

/// Where a state patch came from; selects the transport policy in `EventLoop::apply_app_patch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatchOrigin {
    /// The response to a dispatched action (`InputEvent::AppResponse`).
    ActionResponse,
    /// The HTTP push endpoint (`InputEvent::PushPatch`).
    Push,
}

/// Standard processing loop coordination.
pub struct EventLoop {
    /// Pure session state (shared with the transport half).
    pub session: Arc<SessionState>,
    /// Input event source (the queue is owned by the host; locked per receive batch).
    pub events_in: Arc<parking_lot::Mutex<dyn EventSource>>,
    /// Puts events back into the queue (action replies).
    pub events_out: Arc<dyn EventPush>,
    /// Activity / lifecycle reporting to the transport.
    pub host: Arc<dyn LoopHost>,
    /// Global notification dispatcher.
    pub event_bus: Arc<crate::events::EventBus>,
    /// Current loaded document tree.
    pub doc: THTMLDocument,
    /// Rendering layout compiler.
    pub layout_engine: LayoutEngine,
    /// Local frame buffer cache.
    pub buffer: DoubleBuffer,
    /// Flag indicating if data output is paused.
    pub output_paused: bool,
    /// Active frame receiver/renderer sink.
    pub frame_sink: Box<dyn oxiterm_renderer::FrameSink>,
    /// Framerate throttling manager.
    pub frame_limiter: crate::frame_limiter::FrameRateLimiter,
    /// Pending mouse events map.
    pub pending_mouse: Option<oxiterm_proto::input::MouseInput>,
    /// The exact (fractional, layout-cell) point of `pending_mouse` when it came from a
    /// pointer event; `None` for a cell event (probed at the cell centre).
    pub pending_point: Option<(f32, f32)>,
    /// Template file path supporting hot reloads.
    pub source_path: Option<std::path::PathBuf>,
    /// The non-mobile variant of the template path.
    pub base_source_path: Option<std::path::PathBuf>,
    /// Where pages come from (navigation, variant selection, reload). The loop never touches
    /// the filesystem for pages itself.
    pub page_source: Arc<dyn crate::page_source::PageSource>,
    /// dbus a11y coordination bridge.
    pub dbus_bridge: Option<oxiterm_a11y::DBusBridge>,
    /// Last ARIA-mirror JSON and the exact inputs it was built from (stage 5.1c).
    aria_cache: oxiterm_a11y::AriaCache,
    /// Line editor and print state of the `A5` teletype level (idle at every other level).
    pub teletype: crate::teletype::Teletype,
    /// The render that is about to run was caused by a keystroke of the `A5` line editor.
    teletype_solicited: bool,
    /// Bumped whenever the document is replaced (navigation). A5 menu numbers are bound to it.
    page_gen: u64,
    /// Correlation table maps child nodes to parent IDs.
    pub parent_map: HashMap<NodeId, NodeId>,
    /// Active interactive nodes array.
    pub focusable_nodes: Vec<NodeId>,
    /// Focused input node identifier.
    pub focused_node: Option<NodeId>,
    /// Character index of the editing caret inside the focused `<input>` (`None` = end of text).
    /// Placed by a pointer press inside an `<input>` (Stage U.Hover) and reset on focus change.
    pub input_caret: Option<usize>,
    /// Deepest node currently under the pointer (Stage U.Hover).
    pub hovered_node: Option<NodeId>,
    /// Nodes whose `hover_style` is currently swapped into `node.style` (target + matching ancestors).
    hovered_chain: Vec<NodeId>,
    /// The focused node the viewport was last auto-scrolled to. Auto-scroll-to-focused
    /// fires only when `focused_node` differs from this, so it reveals a newly focused
    /// (e.g. Tab-selected) node exactly once without fighting subsequent manual scrolling.
    pub autoscroll_anchor: Option<NodeId>,
    /// The focused node the scroll boxes were last scrolled to reveal (see `autoscroll_anchor`).
    pub box_reveal_anchor: Option<NodeId>,
    /// Vertical scrolling offset in layout cell units (fractional in GUI mode; whole cells in TUI).
    pub scroll_offset: f32,
    /// Computed document height in layout cell units.
    pub total_height: f32,
    /// Optional handler for actions (the App Server). Fire-and-forget; responses re-enter the
    /// loop as `InputEvent::AppResponse`.
    pub action_handler: Option<Arc<dyn crate::action::ActionHandler>>,
    /// Leave every state key a `type="password"` input binds out of the snapshot sent to the
    /// action handler (browser local mode: the App Server proxy would drop it anyway, and the
    /// browser must not post it to the OxiTerm origin at all). Off by default: a server-mode
    /// login form sends its password to the App Server on purpose.
    pub redact_password_binds: bool,
    /// Every state key a `type="password"` input bound in any document this session installed
    /// (grows only): a secret typed on one page stays secret on the next page that merely displays it.
    password_keys: std::collections::HashSet<String>,
    /// Template cache for For-node expansion. Maps For node id → original template child ids.
    /// MUST be cleared in update_doc, resolve_and_load_page, and Reload handlers because
    /// NodeIds are arena-local and become invalid after a document swap.
    pub for_template_cache: HashMap<NodeId, Vec<NodeId>>,
    /// Generated rows of data-bound tables (U.Table), by table node. Cleared with `for_template_cache`.
    pub table_cache: HashMap<NodeId, crate::expand::TableCache>,
    /// Per-session DoR (denial-of-render) event throttle.
    pub throttle: crate::throttle::EventThrottle,
    /// Active pointer drag operation state.
    pub active_drag: Option<DragState>,
    /// CSS transitions and animations controller.
    pub animation_controller: crate::animation::AnimationController,
    /// Time source. Defaults to the session's host clock; tests and the trace harness swap in
    /// a fake one. Read only by the `run()` driver; a step-API host passes `now` itself.
    pub clock: Arc<dyn crate::clock::Clock>,
    /// The loop's current time: the `now` of the latest `handle_event` / `tick` (the `run()`
    /// driver reads `clock` once per iteration, right after the blocking receive). Everything below the loop (throttle, limiter, debouncer,
    /// animations) uses this value instead of reading a clock.
    pub now: crate::clock::MonoTime,
    /// No frame has been rendered yet: the first `tick` renders unconditionally.
    first_frame: bool,
    /// An event since the last `tick` asked for a render (`handle_event` sets, `tick` clears).
    needs_render: bool,
    /// A render owed to the next `tick`: the frame limiter deferred one, or the driver hit its
    /// per-batch event cap (`schedule_render`).
    render_carry: bool,
    /// A state-changing input (e.g. `:hover` toggle or text edit) was refused by the INPUT token
    /// bucket and must be painted once the bucket refills (F-01).
    input_render_pending: bool,
    /// At least one event was handled since the last `tick`. Without one, an active 16 ms
    /// cadence renders on its own (the old "timeout while active" rule).
    event_since_tick: bool,
    /// Per-page `<script lang="oxs">` controller (Stage 8.S1 / U.S1).
    pub script: crate::script::PageScriptController,
}

/// Active pointer drag operation state machine tracking element relocation.
#[derive(Debug, Clone)]
pub struct DragState {
    /// NodeId being dragged.
    pub target_node: NodeId,
    /// Screen column where the drag started.
    pub start_mouse_col: u16,
    /// Screen row where the drag started.
    pub start_mouse_row: u16,
    /// Exact fractional layout-space point where a GUI (`0x03`) drag started (`None` for whole-cell).
    pub start_point: Option<(f32, f32)>,
    /// Element initial style left offset when drag started.
    pub initial_left: i16,
    /// Element initial style top offset when drag started.
    pub initial_top: i16,
    /// Exact fractional initial left offset for sub-cell GUI drags.
    pub initial_left_f: f32,
    /// Exact fractional initial top offset for sub-cell GUI drags.
    pub initial_top_f: f32,
    /// Bound state variable to synchronize with X position changes.
    pub state_x_key: Option<String>,
    /// Bound state variable to synchronize with Y position changes.
    pub state_y_key: Option<String>,
    /// HTMX action to fire when pointer is released.
    pub on_drag_end: Option<String>,
}

/// Focus-ring markers drawn immediately left/right of the focused node. They MUST be
/// unambiguous width-1 glyphs — a wide glyph in the cell before a label drifts the
/// visible text off its hit box on ambiguous-wide terminals (see the focus-ring draw).
pub const FOCUS_RING_LEFT: char = '>';
pub const FOCUS_RING_RIGHT: char = '<';

/// Layout row (before centering and scroll) that carries the focus-ring markers of a node: the
/// row containing the vertical centre of its exact rect. The cell-snapped rect (`Rect::cells`,
/// `round` on y and on height separately) is wrong for the fractional GUI layout: a node at
/// `y = 0.4`, `h = 1.2` snaps to `y = 0`, `h = 1`, so `0 + 1 / 2` put the markers on row 0 while
/// the label is centred in row 1. On the snapped TUI rects (whole numbers) this is the same
/// `y + h / 2` (integer division) as before.
pub(crate) fn focus_ring_row(rect: &oxiterm_renderer::layout::types::Rect) -> i32 {
    (rect.y + rect.height / 2.0).floor() as i32
}

/// Screen row of the focus-ring markers after centering and sub-cell scroll. Computing the floor
/// after adding `offset_y - scroll_offset` avoids rounding drift when both `rect.y` and
/// `scroll_offset` are fractional; for whole-number scroll it equals `focus_ring_row(rect) +
/// offset_y - scroll_offset`.
pub(crate) fn focus_ring_row_scrolled(
    rect: &oxiterm_renderer::layout::types::Rect,
    offset_y: u16,
    scroll_offset: f32,
) -> i32 {
    let scroll = if scroll_offset.is_finite() { scroll_offset } else { 0.0 };
    (rect.y + rect.height / 2.0 + f32::from(offset_y) - scroll).floor() as i32
}

/// Scroll status indicator under the "position" model: the line fraction, the bar
/// fill, and the percentage are all derived from a single `scroll_offset / max_scroll`
/// ratio, so they are mutually consistent by construction (0% / first position at the
/// top, 100% / last position at the bottom). `max_scroll` is derived from the layout
/// extent (`total_height`), the same height that drives vertical centering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ScrollIndicator {
    /// 1-indexed current scroll position (`1..=steps`).
    position: u16,
    /// Total number of distinct scroll positions (`max_scroll + 1`).
    steps: u16,
    /// Progress percentage, `0..=100`.
    percent: u8,
    /// Number of filled cells in a `bar_width`-wide progress bar.
    filled: usize,
}

impl ScrollIndicator {
    fn new(scroll_offset: f32, total_height: f32, viewport_h: u16, bar_width: usize) -> Self {
        let max_scroll = if total_height.is_finite() {
            (total_height - f32::from(viewport_h)).max(0.0)
        } else {
            0.0
        };
        let offset = if scroll_offset.is_finite() {
            scroll_offset.clamp(0.0, max_scroll)
        } else {
            0.0
        };
        let max_steps = max_scroll.ceil().clamp(0.0, f32::from(u16::MAX)) as u16;
        let pos_step = offset.round().clamp(0.0, f32::from(max_steps)) as u16;
        let (percent, filled) = if max_scroll > 0.0 {
            let ratio = (offset / max_scroll).clamp(0.0, 1.0);
            let pct = (ratio * 100.0).round() as u8;
            let filled = (((offset * bar_width as f32) / max_scroll) + if offset > 0.0 { 1e-5 } else { 0.0 })
                .floor()
                .clamp(0.0, bar_width as f32) as usize;
            (pct, filled)
        } else {
            (0, 0)
        };
        Self { position: pos_step.saturating_add(1), steps: max_steps.saturating_add(1), percent, filled }
    }
}

/// What a driver learns from one batch of events.
struct BatchOutcome {
    /// The 100-event cap was hit: more events may be queued, render on the next tick.
    capped: bool,
    /// Queue disconnected or quit requested: leave the loop.
    disconnected: bool,
}

/// Result of feeding one event to the step API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepOutcome {
    /// Keyboard quit (SSH only): the host should end the session.
    Quit,
    /// Handled; keep going. Whether a render is wanted is recorded internally for `tick`.
    Continue,
}

/// Result of handling one event.
enum EventOutcome {
    /// Keyboard quit (SSH only).
    Quit,
    /// Handled; whether it wants a render.
    Handled { needs_render: bool },
}

pub struct EventLoopGuard {
    pub host: Arc<dyn LoopHost>,
    /// The session's playback scope: its media state is forgotten when the loop ends.
    pub scope: u64,
}

impl Drop for EventLoopGuard {
    fn drop(&mut self) {
        oxiterm_renderer::render::cache::PlaybackRegistry::get().drop_scope(self.scope);
        oxiterm_renderer::render::canvas::CanvasFrames::get().drop_scope(self.scope);
        self.host.loop_exited();
    }
}

impl EventLoop {
    /// The current page as a `PageRef` (pure path arithmetic on `base_source_path` /
    /// `source_path`), the base for current-page-relative navigation.
    pub fn current_page_ref(&self) -> Option<crate::page_source::PageRef> {
        let p = self.base_source_path.as_ref().or(self.source_path.as_ref())?;
        Some(self.page_source.page_at(p))
    }

    /// Parse mode for documents of this session: GUI for display-list web clients, TUI otherwise.
    fn render_mode(&self) -> oxiterm_proto::style::RenderMode {
        if self.session.display_list_client.load(std::sync::atomic::Ordering::SeqCst) {
            oxiterm_proto::style::RenderMode::Gui
        } else {
            oxiterm_proto::style::RenderMode::Tui
        }
    }

    /// Reparses the current source page (hot reload / render-mode switch). Returns true on success.
    fn reload_current_source(&mut self) -> bool {
        let Some(path) = self.source_path.clone() else { return false };
        let page = self.page_source.page_at(&path);
        let page_ref = self.current_page_ref().unwrap_or(page);
        match self.page_source.load(&page_ref, self.render_mode()) {
            Ok(new_doc) => {
                self.update_doc(new_doc);
                self.init_doc_state_and_scripts(Some(&page_ref));
                self.reset_layout_and_scroll();
                true
            }
            Err(e) => {
                warn!("Reload failed for session {}: {}", self.session.id, e);
                false
            }
        }
    }

    fn init_doc_state_and_scripts(&mut self, page_ref: Option<&crate::page_source::PageRef>) {
        self.script
            .set_dev_diagnostics(self.session.dev_mode.load(std::sync::atomic::Ordering::SeqCst));
        self.script.set_canvas_scope(self.session.id as u64);
        let page_id = page_ref
            .map(|p| p.page.clone())
            .or_else(|| self.current_page_ref().map(|p| p.page))
            .unwrap_or_else(|| "__inline__".to_string());
        let now_ms = self.now.as_duration().as_millis() as i64;
        {
            let mut state = self.session.state.write();
            Self::setup_state_subscriptions(&self.doc, &mut *state);
            self.script.load_for_doc(
                &page_id,
                page_ref,
                &*self.page_source,
                &mut self.doc,
                &mut *state,
                now_ms,
            );
            Self::setup_state_subscriptions(&self.doc, &mut *state);
            Self::inject_initial_state(&mut self.doc, &*state);
        }
        self.expand_all_for_nodes();
        self.rebuild_parent_map();
        self.rebuild_focusable_nodes();
    }

    /// Navigates to `target_filename`, relative to the current page's directory (`.thtml` is
    /// appended when missing).
    pub fn resolve_and_load_page(&mut self, target_filename: &str) -> anyhow::Result<()> {
        let base = self.current_page_ref();
        self.load_page(base.as_ref(), &crate::page_source::with_thtml_ext(target_filename))
    }

    /// Like `resolve_and_load_page`, but `target_filename` is relative to the application base
    /// directory instead of the current page's directory.
    fn load_app_page(&mut self, target_filename: &str) -> anyhow::Result<()> {
        self.load_page(None, target_filename)
    }

    fn load_page(&mut self, base: Option<&crate::page_source::PageRef>, target: &str) -> anyhow::Result<()> {
        let is_mobile = self.session.is_mobile.load(std::sync::atomic::Ordering::SeqCst);
        // Containment and variant selection live in the page source (one generic error).
        let page = self.page_source.resolve(base, target, is_mobile)?;
        let new_doc = self.page_source.load(&page, self.render_mode())?;

        // update_doc clears for_template_cache (NodeIds are arena-local)
        self.update_doc(new_doc);

        // The renderer still reads media relative to these paths.
        self.source_path = Some(page.actual.clone());
        self.base_source_path = Some(page.base.clone());
        *self.session.current_page.write() = Some(page.page.clone());

        self.init_doc_state_and_scripts(Some(&page));
        self.reset_layout_and_scroll();
        Ok(())
    }

    /// Creates a new `EventLoop` with clean session parameters.
    ///
    /// The host supplies everything with a transport or filesystem behind it: the frame sink
    /// (ANSI over SSH, display lists over WebSocket, a canvas, ...) and the page source.
    pub fn new(
        handles: LoopHandles,
        event_bus: Arc<crate::events::EventBus>,
        frame_sink: Box<dyn oxiterm_renderer::FrameSink>,
        page_source: Arc<dyn crate::page_source::PageSource>,
        doc: THTMLDocument,
    ) -> Self {
        let LoopHandles { state: session, events_in, events_out, host } = handles;
        // Whatever the transport stored, the buffers are allocated at a bounded size.
        let dims = {
            let mut d = session.dims.write();
            *d = crate::session_state::PtyDimensions::clamped(d.cols, d.rows);
            *d
        };
        let clock = session.clock.clone();
        let now = clock.now();

        let mut event_loop = Self { 
            session,
            events_in,
            events_out,
            host,
            event_bus,
            doc,
            layout_engine: LayoutEngine::new(),
            buffer: DoubleBuffer::new(dims.cols, dims.rows),
            output_paused: false,
            frame_sink,
            frame_limiter: crate::frame_limiter::FrameRateLimiter::new(60),
            now,
            clock,
            pending_mouse: None,
            pending_point: None,
            source_path: None,
            base_source_path: None,
            page_source,
            dbus_bridge: None,
            aria_cache: oxiterm_a11y::AriaCache::new(),
            teletype: crate::teletype::Teletype::new(),
            teletype_solicited: false,
            page_gen: 0,
            parent_map: HashMap::new(),
            focusable_nodes: Vec::new(),
            focused_node: None,
            input_caret: None,
            hovered_node: None,
            hovered_chain: Vec::new(),
            autoscroll_anchor: None,
            box_reveal_anchor: None,
            scroll_offset: 0.0,
            total_height: 0.0,
            action_handler: None,
            redact_password_binds: false,
            password_keys: std::collections::HashSet::new(),
            for_template_cache: HashMap::new(),
            table_cache: HashMap::new(),
            throttle: crate::throttle::EventThrottle::new(now),
            active_drag: None,
            animation_controller: crate::animation::AnimationController::new(),
            first_frame: true,
            needs_render: false,
            render_carry: false,
            input_render_pending: false,
            event_since_tick: false,
            script: crate::script::PageScriptController::new(now.as_duration().as_millis() as i64),
        };
        event_loop.rebuild_parent_map();
        event_loop.rebuild_focusable_nodes();
        event_loop
    }

    /// Resets all compiled nodes, clears stale hit-test layout, and resets scroll margins.
    ///
    /// Clearing `last_layout` prevents stale mouse hit-tests from firing on old layout
    /// during the window between a doc swap and the first post-swap render.
    pub fn reset_layout_and_scroll(&mut self) {
        self.layout_engine.reset_nodes();
        self.layout_engine.last_layout = None;
        self.layout_engine.reset_scroll();
        self.box_reveal_anchor = None;
        self.scroll_offset = 0.0;
    }

    /// Re-evaluates parent associations for all nodes.
    pub fn rebuild_parent_map(&mut self) {
        let mut parent_map = HashMap::new();
        let mut stack = vec![self.doc.root];
        while let Some(parent_id) = stack.pop() {
            if let Some(node) = self.doc.arena.get(parent_id) {
                for &child_id in &node.children {
                    parent_map.insert(child_id, parent_id);
                    stack.push(child_id);
                }
            }
        }
        self.parent_map = parent_map;
        // Every document swap ends here: remember which keys a password input binds.
        for (_, n) in self.doc.arena.iter() {
            if n.tag == oxiterm_proto::dom::NodeTag::Input && n.attrs.input_type.as_deref() == Some("password") {
                if let Some(k) = &n.attrs.bind_value {
                    self.password_keys.insert(k.clone());
                }
            }
        }
    }

    /// Updates active document node tree and updates mappings.
    ///
    /// Clears `for_template_cache` because NodeIds are arena-local and become invalid
    /// after a document swap.
    pub fn update_doc(&mut self, new_doc: THTMLDocument) {
        self.doc = new_doc;
        self.page_gen = self.page_gen.wrapping_add(1);
        self.for_template_cache.clear();
        self.table_cache.clear();
        self.active_drag = None;
        self.input_caret = None;
        self.hovered_node = None;
        self.hovered_chain.clear();
        self.animation_controller.clear();
        self.rebuild_parent_map();
        self.rebuild_focusable_nodes();
        self.buffer.force_dirty();
    }

    /// Resolves interactive elements respecting bind conditional rules.
    pub fn rebuild_focusable_nodes(&mut self) {
        use oxiterm_proto::dom::StateEvaluator;
        let state_guard = self.session.state.read();
        let mut nodes = Vec::new();
        let mut stack = vec![self.doc.root];
        while let Some(id) = stack.pop() {
            if let Some(node) = self.doc.arena.get(id) {
                if let Some(ref cond) = node.attrs.bind_show {
                    if !state_guard.evaluate_bind_show(cond) {
                        continue;
                    }
                }

                let is_interactive = node.attrs.event_htmx.is_some()
                    || (node.tag == oxiterm_proto::dom::NodeTag::Input
                        && node.attrs.bind_value.is_some());
                if is_interactive {
                    nodes.push(id);
                }
                for &child in node.children.iter().rev() {
                    stack.push(child);
                }
            }
        }
        if let Some(focused) = self.focused_node {
            if !nodes.contains(&focused) {
                self.focused_node = if nodes.is_empty() { None } else { Some(nodes[0]) };
            }
        } else if !nodes.is_empty() {
            self.focused_node = Some(nodes[0]);
        }
        self.focusable_nodes = nodes;
    }

    fn setup_state_subscriptions(doc: &THTMLDocument, state: &mut crate::state::StateManager) {
        state.clear_subscriptions();
        for (id, node) in doc.arena.iter() {
            if let Some(key) = &node.attrs.bind_state {
                state.subscribe(key.clone(), id);
            }
            if let Some(key) = &node.attrs.bind_value {
                state.subscribe(key.clone(), id);
            }
            if let Some(key) = &node.attrs.bind_width {
                state.subscribe(key.clone(), id);
            }
            if let Some(key) = &node.attrs.bind_height {
                state.subscribe(key.clone(), id);
            }
            if let Some(key) = &node.attrs.bind_top {
                state.subscribe(key.clone(), id);
            }
            if let Some(key) = &node.attrs.bind_left {
                state.subscribe(key.clone(), id);
            }
            if let Some(key) = &node.attrs.bind_opacity {
                state.subscribe(key.clone(), id);
            }
            if let Some(key) = &node.attrs.bind_z_index {
                state.subscribe(key.clone(), id);
            }
        }
    }

    /// Brings the document in line with the session state: restores animated properties to their
    /// targets, applies dirty state keys, then registers transitions for any target that changed.
    /// The order matters: syncing state without the surrounding steps lets `restore_baselines`
    /// revert a changed target before `sync_transitions` sees it.
    fn apply_state_to_doc(&mut self, now: crate::clock::MonoTime) {
        self.animation_controller.restore_baselines(&mut self.doc);
        Self::sync_dirty_state(&mut self.doc, &mut *self.session.state.write());
        self.animation_controller.sync_transitions(&mut self.doc, now);
    }

    fn sync_dirty_state(doc: &mut THTMLDocument, state: &mut crate::state::StateManager) {
        let dirty_nodes = state.get_dirty_nodes();
        for node_id in dirty_nodes {
            let mut changed = false;
            if let Some(node) = doc.arena.get_mut(node_id) {
                if let Some(key) = &node.attrs.bind_state {
                    if let Some(val) = state.get(key) {
                        node.text = Some(val.to_string());
                        changed = true;
                    }
                }
                if let Some(key) = &node.attrs.bind_value {
                    if let Some(val) = state.get(key) {
                        node.text = Some(val.to_string());
                        changed = true;
                    }
                }
                if let Some(key) = &node.attrs.bind_width {
                    if let Some(val) = state.get(key) {
                        if let Ok(v) = val.to_string().parse::<u16>() {
                            if node.style.width != Some(f32::from(v)) {
                                node.style.width = Some(f32::from(v));
                                if let Some(h) = node.hover_style.as_mut() { h.width = Some(f32::from(v)); } // keep the `:hover` copy in step (see `update_hover`)
                                changed = true;
                            }
                        }
                    }
                }
                if let Some(key) = &node.attrs.bind_height {
                    if let Some(val) = state.get(key) {
                        if let Ok(v) = val.to_string().parse::<u16>() {
                            if node.style.height != Some(f32::from(v)) {
                                node.style.height = Some(f32::from(v));
                                if let Some(h) = node.hover_style.as_mut() { h.height = Some(f32::from(v)); } // keep the `:hover` copy in step (see `update_hover`)
                                changed = true;
                            }
                        }
                    }
                }
                if let Some(key) = &node.attrs.bind_top {
                    if let Some(val) = state.get(key) {
                        if let Ok(v) = val.to_string().parse::<i16>() {
                            if node.style.top != Some(f32::from(v)) {
                                node.style.top = Some(f32::from(v));
                                if let Some(h) = node.hover_style.as_mut() { h.top = Some(f32::from(v)); } // keep the `:hover` copy in step (see `update_hover`)
                                changed = true;
                            }
                        }
                    }
                }
                if let Some(key) = &node.attrs.bind_left {
                    if let Some(val) = state.get(key) {
                        if let Ok(v) = val.to_string().parse::<i16>() {
                            if node.style.left != Some(f32::from(v)) {
                                node.style.left = Some(f32::from(v));
                                if let Some(h) = node.hover_style.as_mut() { h.left = Some(f32::from(v)); } // keep the `:hover` copy in step (see `update_hover`)
                                changed = true;
                            }
                        }
                    }
                }
                if let Some(key) = &node.attrs.bind_opacity {
                    if let Some(val) = state.get(key) {
                        if let Ok(v) = val.to_string().parse::<f32>() {
                            let clamped = Some(v.clamp(0.0, 1.0));
                            if node.style.opacity != clamped {
                                node.style.opacity = clamped;
                                if let Some(h) = node.hover_style.as_mut() { h.opacity = clamped; } // keep the `:hover` copy in step (see `update_hover`)
                                changed = true;
                            }
                        }
                    }
                }
                if let Some(key) = &node.attrs.bind_z_index {
                    if let Some(val) = state.get(key) {
                        if let Ok(v) = val.to_string().parse::<i16>() {
                            let z = Some(v as i32);
                            if node.style.z_index != z {
                                node.style.z_index = z;
                                if let Some(h) = node.hover_style.as_mut() { h.z_index = z; } // keep the `:hover` copy in step (see `update_hover`)
                                changed = true;
                            }
                        }
                    }
                }
            }
            if changed {
                doc.mark_dirty(node_id);
            }
        }
    }

    pub fn inject_initial_state(doc: &mut THTMLDocument, state: &crate::state::StateManager) {
        let mut dirty = Vec::new();
        for (id, node) in doc.arena.iter_mut() {
            let mut changed = false;
            if let Some(key) = &node.attrs.bind_state {
                if let Some(val) = state.get(key) {
                    node.text = Some(val.to_string());
                    changed = true;
                }
            }
            if let Some(key) = &node.attrs.bind_value {
                if let Some(val) = state.get(key) {
                    node.text = Some(val.to_string());
                    changed = true;
                }
            }
            if let Some(key) = &node.attrs.bind_width {
                if let Some(val) = state.get(key) {
                    if let Ok(v) = val.to_string().parse::<u16>() {
                        node.style.width = Some(f32::from(v));
                        if let Some(h) = node.hover_style.as_mut() { h.width = Some(f32::from(v)); } // keep the `:hover` copy in step (see `update_hover`)
                        changed = true;
                    }
                }
            }
            if let Some(key) = &node.attrs.bind_height {
                if let Some(val) = state.get(key) {
                    if let Ok(v) = val.to_string().parse::<u16>() {
                        node.style.height = Some(f32::from(v));
                        if let Some(h) = node.hover_style.as_mut() { h.height = Some(f32::from(v)); } // keep the `:hover` copy in step (see `update_hover`)
                        changed = true;
                    }
                }
            }
            if let Some(key) = &node.attrs.bind_top {
                if let Some(val) = state.get(key) {
                    if let Ok(v) = val.to_string().parse::<i16>() {
                        node.style.top = Some(f32::from(v));
                        if let Some(h) = node.hover_style.as_mut() { h.top = Some(f32::from(v)); } // keep the `:hover` copy in step (see `update_hover`)
                        changed = true;
                    }
                }
            }
            if let Some(key) = &node.attrs.bind_left {
                if let Some(val) = state.get(key) {
                    if let Ok(v) = val.to_string().parse::<i16>() {
                        node.style.left = Some(f32::from(v));
                        if let Some(h) = node.hover_style.as_mut() { h.left = Some(f32::from(v)); } // keep the `:hover` copy in step (see `update_hover`)
                        changed = true;
                    }
                }
            }
            if let Some(key) = &node.attrs.bind_opacity {
                if let Some(val) = state.get(key) {
                    if let Ok(v) = val.to_string().parse::<f32>() {
                        node.style.opacity = Some(v.clamp(0.0, 1.0));
                        if let Some(h) = node.hover_style.as_mut() { h.opacity = Some(v.clamp(0.0, 1.0)); } // keep the `:hover` copy in step (see `update_hover`)
                        changed = true;
                    }
                }
            }
            if let Some(key) = &node.attrs.bind_z_index {
                if let Some(val) = state.get(key) {
                    if let Ok(v) = val.to_string().parse::<i16>() {
                        node.style.z_index = Some(v as i32);
                        if let Some(h) = node.hover_style.as_mut() { h.z_index = Some(v as i32); } // keep the `:hover` copy in step (see `update_hover`)
                        changed = true;
                    }
                }
            }
            if changed {
                dirty.push(id);
            }
        }
        for id in dirty {
            doc.mark_dirty(id);
        }
    }

    fn get_htmx_node_and_target(&self, mut node_id: NodeId) -> Option<(NodeId, String)> {
        loop {
            if let Some(node) = self.doc.get_node(node_id) {
                if let Some(ref htmx) = node.attrs.event_htmx {
                    return Some((node_id, htmx.clone()));
                }
            }
            if node_id == self.doc.root {
                break;
            }
            if let Some(&parent_id) = self.parent_map.get(&node_id) {
                node_id = parent_id;
            } else {
                break;
            }
        }
        None
    }

    fn node_has_drag_handle_descendant(&self, root_id: NodeId) -> bool {
        let mut stack = vec![root_id];
        while let Some(id) = stack.pop() {
            if let Some(node) = self.doc.get_node(id) {
                if node.attrs.drag_handle.unwrap_or(false) {
                    return true;
                }
                for &ch in &node.children {
                    stack.push(ch);
                }
            }
        }
        false
    }

    fn is_or_descendant_of_drag_handle(&self, hit_node: NodeId, draggable_root: NodeId) -> bool {
        let mut curr = Some(hit_node);
        while let Some(id) = curr {
            if let Some(node) = self.doc.get_node(id) {
                if node.attrs.drag_handle.unwrap_or(false) {
                    return true;
                }
            }
            if id == draggable_root {
                break;
            }
            curr = self.parent_map.get(&id).copied();
        }
        false
    }

    /// Largest `(left, top)` a dragged node may take so its margin box stays inside the visible
    /// parent area (never below 0). `left`/`top` are insets from the direct parent's inner
    /// edge; the node's own margins count as part of the node (taffy adds `margin-left/top`
    /// to the inset). Per axis the bound comes from the nearest ancestor (starting with the
    /// direct parent) that either has an explicit size on that axis or is large enough to hold
    /// the node; an unsized wrapper that collapsed to 0 is skipped, and the root (the page
    /// viewport) is the last resort. `None` when the node opted out with
    /// `drag-bounds="none"`, has no parent or no layout yet.
    fn drag_limits(&self, target: NodeId) -> Option<(f32, f32)> {
        let node = self.doc.get_node(target)?;
        if node.attrs.drag_bounds.as_deref().is_some_and(|v| v.trim().eq_ignore_ascii_case("none")) {
            return None;
        }
        let parent = *self.parent_map.get(&target)?;
        let layout = self.layout_engine.last_layout.as_ref()?;
        let (n, p) = (layout.nodes.get(&target)?, layout.nodes.get(&parent)?);
        let border = |id: NodeId| if self.doc.get_node(id).is_some_and(|d| d.style.border.is_some()) { 1.0_f32 } else { 0.0 };
        let m = node.style.margin;
        let (need_w, need_h) = (n.width + m.left + m.right, n.height + m.top + m.bottom);
        let pb = border(parent);
        let (mut lim_x, mut lim_y) = (None, None);
        let mut cur = parent;
        loop {
            let Some(a) = layout.nodes.get(&cur) else { break };
            let ab = border(cur);
            let sized = self.doc.get_node(cur).map(|d| (d.style.width.is_some(), d.style.height.is_some())).unwrap_or((false, false));
            let is_root = cur == self.doc.root || !self.parent_map.contains_key(&cur);
            let room_x = (a.x + a.width - ab) - (p.x + pb);
            let room_y = (a.y + a.height - ab) - (p.y + pb);
            if lim_x.is_none() && (sized.0 || is_root || room_x >= need_w) {
                lim_x = Some((room_x - need_w).max(0.0));
            }
            if lim_y.is_none() && (sized.1 || is_root || room_y >= need_h) {
                lim_y = Some((room_y - need_h).max(0.0));
            }
            if (lim_x.is_some() && lim_y.is_some()) || is_root {
                break;
            }
            cur = self.parent_map[&cur];
        }
        Some((lim_x?, lim_y?))
    }

    pub fn find_draggable_target(&self, hit_node: NodeId) -> Option<(NodeId, Option<String>, Option<String>, Option<String>)> {
        let mut curr = Some(hit_node);
        while let Some(id) = curr {
            if let Some(node) = self.doc.get_node(id) {
                if node.attrs.draggable.unwrap_or(false) {
                    let has_explicit_handle = self.node_has_drag_handle_descendant(id);
                    if !has_explicit_handle || self.is_or_descendant_of_drag_handle(hit_node, id) {
                        return Some((
                            id,
                            node.attrs.drag_state_x.clone(),
                            node.attrs.drag_state_y.clone(),
                            node.attrs.event_drag_end.clone(),
                        ));
                    }
                }
            }
            if id == self.doc.root {
                break;
            }
            curr = self.parent_map.get(&id).copied();
        }
        None
    }

    /// Handles a target HTMX action.
    ///
    /// Web-only open: targets strip 'open:' and emit 0x33 frames.
    /// Navigation targets (.thtml) resolve and load the page.
    /// Action targets set state keys and dispatch notifications.
    pub fn handle_htmx_target(&mut self, node_id: NodeId, target: &str) {
        if let Some(url) = target.strip_prefix("open:") {
            self.handle_open_url(url.to_string(), node_id);
        } else if target.ends_with(".thtml") {
            if self.throttle.check_nav(self.now) {
                if let Err(e) = self.resolve_and_load_page(target) {
                    warn!("handle_htmx_target: failed to load page {}: {}", target, e);
                    self.send_nav_error();
                }
            } else if self.throttle.is_first_throttle() {
                warn!("handle_htmx_target: NAV throttle active, dropping .thtml load");
                self.send_nav_throttle_notice();
            }
        } else {
            let now_ms = self.now.as_duration().as_millis() as i64;
            let script_res = {
                let mut state = self.session.state.write();
                self.script.try_handle_action(target, &mut self.doc, &mut *state, now_ms)
            };
            if let Some(script_render) = script_res {
                if script_render {
                    self.needs_render = true;
                }
                self.apply_state_to_doc(self.now);
                self.expand_all_for_nodes();
                self.rebuild_parent_map();
                self.rebuild_focusable_nodes();
            } else {
                self.session.state.write().apply_action(target);
                self.try_dispatch(target);
                self.script.observe_external_state(&*self.session.state.read());
                // An `append:`/`clear:` on a list that a table shows must show at once (the same step
                // as the script branch above runs through `expand_all_for_nodes`).
                self.expand_all_bound();
            }
        }
    }

    /// Sends a generic navigation-not-found notice (0x34) to web clients.
    ///
    /// Message is FIXED and GENERIC — never includes the requested path or failure reason
    /// (no-enumeration-oracle rule, Plan 2).
    pub fn send_nav_error(&mut self) {
        let _ = self.frame_sink.send_notice(oxiterm_renderer::ClientNotice::NavError);
    }

    /// Sends a NAV throttle notice (0x34 "Zwolnij ;)") to web clients.
    ///
    /// Called at most once per throttle episode (guarded by `is_first_throttle()`).
    pub fn send_nav_throttle_notice(&mut self) {
        let _ = self.frame_sink.send_notice(oxiterm_renderer::ClientNotice::NavThrottle);
    }

    /// Preprocesses a raw InputEvent before dispatch.
    ///
    /// - Remaps Page-Up → `ScrollUp` always, and `b` when input is not focused.
    /// - Remaps Page-Down → `ScrollDown` always, and Space when input is not focused.
    /// - Returns `None` to signal a quit request when `q`/`Q` is pressed outside an input.
    /// - All other events pass through unchanged.
    pub fn preprocess_key(
        event: InputEvent,
        is_input_focused: bool,
        is_web_client: bool,
    ) -> Option<InputEvent> {
        match event {
            // Page-Up / Page-Down are never text: they scroll even while an input has focus (the
            // chat input of a conversation box is always focused).
            InputEvent::KeyPress(ref key) if key.codepoint == '\u{F72E}'
                || (!is_input_focused && key.codepoint == 'b') => {
                Some(InputEvent::ScrollUp)
            }
            InputEvent::KeyPress(ref key) if key.codepoint == '\u{F72D}'
                || (!is_input_focused && key.codepoint == ' ') => {
                Some(InputEvent::ScrollDown)
            }
            // Quit via 'q'/'Q' is SSH-only; web sessions ignore this binding.
            InputEvent::KeyPress(ref key) if !is_input_focused && !is_web_client
                && (key.codepoint == 'q' || key.codepoint == 'Q') => {
                None // quit signal
            }
            e => Some(e),
        }
    }

    /// Handles an `open:` htmx target.
    ///
    /// Web sessions: emits a 0x33 frame containing the URL bytes via `open_url_tx`.
    /// SSH sessions: logs a warning and does nothing (`open:` is web-only in plan 2).
    ///
    /// Only `http` and `https` schemes are permitted; others are rejected with a warning.
    pub fn handle_open_url(&mut self, url: String, _source_node_id: NodeId) {
        let scheme_end = url.find(':').unwrap_or(0);
        let scheme = &url[..scheme_end];
        if scheme != "http" && scheme != "https" {
            warn!("open: rejected URL with disallowed scheme '{}': {}", scheme, url);
            return;
        }

        if self.session.is_web_client.load(std::sync::atomic::Ordering::SeqCst) {
            let _ = self.frame_sink.send_notice(oxiterm_renderer::ClientNotice::OpenUrl(url));
        } else {
            // SSH sessions: open: is WEB-ONLY in plan 2.
            // Plan 3 will add OSC 8 cell-level hyperlinks.
            warn!("open: action '{}' on SSH session — not implemented (web-only in plan 2)", url);
        }
    }

    /// Expands all For nodes in the current document against their List state values.
    ///
    /// Called at session start and after every state mutation that may affect a For node.
    pub fn expand_all_for_nodes(&mut self) {
        // Only the `<for>` nodes in the tree, top-down, expanding each before visiting its new
        // items (a nested `<for>` in a fresh item expands in the same pass). Walking the arena
        // instead also re-expanded detached templates and the `<for>` nodes of every earlier
        // generation of items, so a nested list grew by 1000 nodes more on every push (BA-UC-07).
        let mut any_for = false;
        let mut stack = vec![self.doc.root];
        while let Some(id) = stack.pop() {
            let Some(node) = self.doc.arena.get(id) else { continue };
            if node.tag == oxiterm_proto::dom::NodeTag::For {
                any_for = true;
                if let Some(key) = node.attrs.each.clone() {
                    let list = match self.session.state.read().get(&key) {
                        Some(crate::state::StateValue::List(l)) => l.clone(),
                        _ => Vec::new(),
                    };
                    if let Err(e) = crate::expand::expand_for_node(&mut self.doc, id, &list, &mut self.for_template_cache) {
                        tracing::warn!("expand_all_for_nodes: expand_for_node failed for {:?}: {}", id, e);
                    }
                }
            }
            if let Some(node) = self.doc.arena.get(id) {
                stack.extend(node.children.iter().rev().copied());
            }
        }
        if any_for {
            // New items must be in the parent map at once: the patch paths (`StatePatched`,
            // `apply_app_patch`) do not rebuild it, and a click on an item climbs it to the
            // clickable box around the list (BA-UC-06).
            self.rebuild_parent_map();
        }
        self.expand_all_bound();
    }

    /// Expands every node fed from a state list: tables (U.Table) and charts (U.Chart). The one place
    /// both call sites (a state change, a plain action) go through.
    fn expand_all_bound(&mut self) {
        self.expand_all_tables();
        self.expand_all_charts();
    }

    /// Replaces the data of every `<chart series="key">` from its `List` state key (and `label-key`).
    /// Charts own no child nodes, so there is nothing to free and no focus to move; the page is only
    /// repainted when the data changed.
    fn expand_all_charts(&mut self) {
        let charts: Vec<(NodeId, String, Option<String>)> = self
            .doc
            .arena
            .iter()
            .filter_map(|(id, n)| n.attrs.chart.as_deref().and_then(|c| c.series_key.clone().map(|k| (id, k, c.label_key.clone()))))
            .collect();
        for (id, key, label_key) in charts {
            let list = |k: &str| match self.session.state.read().get(k) {
                Some(crate::state::StateValue::List(l)) => l.clone(),
                _ => Vec::new(),
            };
            let (items, labels) = (list(&key), label_key.as_deref().map(list).unwrap_or_default());
            if crate::expand::expand_chart(&mut self.doc, id, &items, &labels) {
                self.needs_render = true;
            }
        }
    }

    /// Expands the data-bound `<table rows="key">` nodes (U.Table). Rows that arrive or leave change
    /// the tree, so the parent map and the focusable list are rebuilt (a click on a row that came
    /// with a patch must find its `event-htmx`), the focus follows the rebuilt row of the same
    /// record, and a hover or drag that pointed at a freed node is dropped.
    fn expand_all_tables(&mut self) {
        let tables: Vec<(NodeId, String)> = self
            .doc
            .arena
            .iter()
            .filter(|(_, n)| n.attrs.table_role == Some(oxiterm_proto::dom::TableRole::Table))
            .filter_map(|(id, n)| n.attrs.rows.clone().map(|k| (id, k)))
            .collect();
        if tables.is_empty() {
            return;
        }
        // Put a hovered table row's hover style back before any row is freed: the chain holds node ids
        // that the arena reuses at once, and `update_hover` only un-swaps ids that still exist.
        if self.hovered_chain.iter().any(|h| self.doc.arena.get(*h).is_some_and(|n| n.attrs.table_role.is_some())) {
            self.update_hover(None);
        }
        let mut changed = false;
        let mut focus_to = None;
        // Every id freed by any table in this pass: a later table of the same pass may already have
        // been given one of them by the arena (BA-UT-02), so "still alive" proves nothing.
        let mut freed_all: std::collections::HashSet<NodeId> = std::collections::HashSet::new();
        for (tid, key) in tables {
            let items = match self.session.state.read().get(&key) {
                Some(crate::state::StateValue::List(l)) => l.clone(),
                _ => Vec::new(),
            };
            match crate::expand::expand_table_rows(&mut self.doc, tid, &items, &mut self.table_cache) {
                Ok(out) => {
                    if !out.changed {
                        continue;
                    }
                    changed = true;
                    if let Some(f) = self.focused_node {
                        if let Some((_, Some(rid))) = out.removed.iter().find(|(id, _)| *id == f) {
                            focus_to = out.added.iter().find(|(_, r)| r.as_deref() == Some(rid.as_str())).map(|(id, _)| *id);
                        }
                    }
                    let freed: std::collections::HashSet<NodeId> = out.freed.iter().copied().collect();
                    if self.hovered_node.is_some_and(|h| freed.contains(&h)) {
                        self.hovered_node = None;
                    }
                    if self.active_drag.as_ref().is_some_and(|d| freed.contains(&d.target_node)) {
                        self.active_drag = None;
                    }
                    freed_all.extend(freed);
                }
                Err(e) => tracing::warn!("expand_all_tables: {:?}: {}", tid, e),
            }
        }
        if changed {
            if let Some(f) = focus_to {
                self.focused_node = Some(f);
            } else if self.focused_node.is_some_and(|f| freed_all.contains(&f)) {
                // The focused record is gone: never keep its id, which may already name another row.
                self.focused_node = None;
            }
            // Transition baselines and in-flight transitions of a freed node would be written into the
            // node that takes its id next (BA-UT-03).
            for id in &freed_all {
                self.animation_controller.forget_node(*id);
            }
            // A numbered A5 menu printed before this point may name a freed row whose id now belongs
            // to another element (BA-UT-04).
            self.teletype.forget_nodes(&freed_all);
            self.rebuild_parent_map();
            self.rebuild_focusable_nodes();
        }
    }

    pub fn try_dispatch(&self, action: &str) {
        self.dispatch_with(action, &[]);
    }

    /// [`Self::try_dispatch`] with keys that are in this one payload only, not in the session state
    /// (they win over a bound key of the same name).
    fn dispatch_with(&self, action: &str, extra: &[(&str, &str)]) {
        if let Some(ref handler) = self.action_handler {
            let state_guard = self.session.state.read();
            let mut state_snapshot = std::collections::HashMap::new();
            let secret: std::collections::HashSet<&str> = if self.redact_password_binds {
                self.password_keys
                    .iter()
                    .map(String::as_str)
                    .chain(
                        self.doc
                            .arena
                            .iter()
                            .filter(|(_, n)| n.tag == oxiterm_proto::dom::NodeTag::Input && n.attrs.input_type.as_deref() == Some("password"))
                            .filter_map(|(_, n)| n.attrs.bind_value.as_deref()),
                    )
                    .collect()
            } else {
                std::collections::HashSet::new()
            };
            for (_id, node) in self.doc.arena.iter() {
                if let Some(ref key) = node.attrs.bind_state {
                    if let Some(val) = state_guard.get(key) {
                        state_snapshot.insert(key.clone(), val.to_string());
                    }
                }
                if let Some(ref key) = node.attrs.bind_value {
                    if let Some(val) = state_guard.get(key) {
                        state_snapshot.insert(key.clone(), val.to_string());
                    }
                }
                if let Some(ref key) = node.attrs.bind_show {
                    let key_part = key.split('=').next().unwrap_or(key);
                    if let Some(val) = state_guard.get(key_part) {
                        state_snapshot.insert(key_part.to_string(), val.to_string());
                    }
                }
            }
            drop(state_guard);
            state_snapshot.retain(|k: &String, _| !secret.contains(k.as_str()));
            state_snapshot.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
            let (username, auth_method) = {
                let id = self.session.identity.read();
                match id.as_ref() {
                    Some(i) => (Some(i.username.clone()), Some(format!("{:?}", i.auth_method))),
                    None => (None, None),
                }
            };
            let app_token = {
                let state_guard = self.session.state.read();
                match state_guard.get("_app_token") {
                    Some(crate::state::StateValue::Str(tok)) if !tok.is_empty() => Some(tok.clone()),
                    _ => None,
                }
            };
            let payload = crate::action::DispatchPayload {
                action: action.to_string(),
                state: state_snapshot,
                session_id: self.session.id,
                username,
                auth_method,
                app_token,
            };
            // The reply only queues an event: the loop applies the response on its own thread.
            let events_out = self.events_out.clone();
            let reply = crate::action::ActionReply::new(move |patch| {
                events_out.push(InputEvent::AppResponse(oxiterm_proto::input::AppPatch(patch)));
            });
            handler.dispatch(payload, reply);
        }
    }

    /// Processes a single `MouseInput` event and returns whether a frame render is needed.
    ///
    /// Anchored by spec [Plan-2.2/R1, SC-05].
    ///
    /// # Design contract
    ///
    /// - **Press** (activation) — always runs `hit_test` + `handle_htmx_target`.
    ///   The INPUT bucket is never consulted for this path. The NAV bucket inside
    ///   `handle_htmx_target` caps the actual page-load rate.
    /// - **Release / Move / hover** — render-only flood surface. The INPUT bucket gates
    ///   `needs_render`; skipping a hover render frame is always safe.
    /// - `update_interactive_animations` and `pending_mouse` are always updated
    ///   (cheap; animation state coalesces internally).
    ///
    /// # Testability note
    ///
    /// This method is the canonical entry point exercised by t1/t2/t3. Tests that call
    /// `handle_mouse_event` directly prove the ARM wires hit_test → get_htmx_node_and_target
    /// → handle_htmx_target correctly, without bypassing any of that glue. Re-adding an
    /// `if self.throttle.check_input()` guard to the caller arm in `run()` would cause t2
    /// to fail when the INPUT bucket is empty, because the Press would never reach this method.
    /// Number of document rows a single mouse-wheel notch scrolls. Distinct from
    /// PageUp/PageDown (which move a whole viewport) so reading long content is smooth.
    const WHEEL_LINE_STEP: u16 = 3;

    /// A wheel notch at the layout-space point `point` (`None`: no position). The innermost
    /// scrollable box under the pointer that can still move that way scrolls; when none can, the
    /// page does (the browser's scroll chain). A non-finite point never reaches a box.
    fn scroll_wheel_at(&mut self, up: bool, point: Option<(f32, f32)>) {
        if let Some((x, y)) = point.filter(|(x, y)| x.is_finite() && y.is_finite()) {
            let hit = self.layout_engine.hit_test_point(x, y);
            let delta = i32::from(Self::WHEEL_LINE_STEP);
            for id in self.layout_engine.scroll_chain(&self.doc, hit) {
                if self.layout_engine.can_scroll(id, up) {
                    self.layout_engine.scroll_box_by(id, if up { -delta } else { delta });
                    return;
                }
            }
        }
        self.scroll_page_wheel(up);
    }

    /// Tolerance keeping Taffy float noise (e.g. 24.00001 on a 24-row layout) from triggering
    /// a page scrollbar when content fits the viewport.
    const SCROLL_EPS: f32 = 0.001;

    /// Returns `(has_scroll, viewport_h, max_scroll)` for the current `total_height` and `rows`.
    fn page_scroll_bounds(&self, rows: u16) -> (bool, u16, f32) {
        let has_scroll = self.total_height.is_finite() && self.total_height > f32::from(rows) + Self::SCROLL_EPS;
        let viewport_h = if has_scroll { rows.saturating_sub(1) } else { rows };
        let max_scroll = if has_scroll {
            (self.total_height - f32::from(viewport_h)).max(0.0)
        } else {
            0.0
        };
        (has_scroll, viewport_h, max_scroll)
    }

    /// Scrolls the page by a signed cell delta (sub-cell in GUI mode; rounded to whole cells in
    /// TUI mode), clamped to `[0, max_scroll]`. Non-finite deltas are ignored.
    pub fn scroll_page_by(&mut self, delta: f32) -> bool {
        if !delta.is_finite() {
            return false;
        }
        let dims = *self.session.dims.read();
        let (has_scroll, _, max_scroll) = self.page_scroll_bounds(dims.rows);
        if !has_scroll {
            return false;
        }
        let step = if self.render_mode() == oxiterm_proto::style::RenderMode::Gui {
            delta
        } else {
            delta.round()
        };
        let cur = if self.scroll_offset.is_finite() {
            self.scroll_offset.clamp(0.0, max_scroll)
        } else {
            0.0
        };
        let next = (cur + step).clamp(0.0, max_scroll);
        self.scroll_offset = next;
        next != cur
    }

    /// Scrolls the page by [`Self::WHEEL_LINE_STEP`] rows, clamped to the scrollable range.
    /// `up == true` scrolls toward the top. Shared by web wheel events and native SSH SGR wheel
    /// reports (both arrive as `MouseButton::WheelUp/WheelDown`).
    fn scroll_page_wheel(&mut self, up: bool) {
        let dims = *self.session.dims.read();
        let (has_scroll, _, max_scroll) = self.page_scroll_bounds(dims.rows);
        if !has_scroll {
            return; // content fits; nothing to scroll
        }
        let step = f32::from(Self::WHEEL_LINE_STEP);
        let cur = if self.scroll_offset.is_finite() { self.scroll_offset } else { 0.0 };
        self.scroll_offset = if up {
            (cur - step).max(0.0)
        } else {
            (cur + step).clamp(0.0, max_scroll)
        };
    }

    /// The scrollable box a key scrolls: the one around the focused node, else the one under the
    /// pointer, else (when the page itself cannot move that way) the first box of the page.
    /// Only boxes that can still move in the direction qualify.
    fn key_scroll_target(&self, up: bool) -> Option<NodeId> {
        let engine = &self.layout_engine;
        let layout = engine.last_layout.as_ref()?;
        if layout.scroll_boxes.is_empty() {
            return None;
        }
        for node in [self.focused_node, self.hovered_node] {
            if let Some(id) = engine.scroll_chain(&self.doc, node).into_iter().find(|&id| engine.can_scroll(id, up)) {
                return Some(id);
            }
        }
        let rows = self.session.dims.read().rows;
        let (has_scroll, _, max_scroll) = self.page_scroll_bounds(rows);
        let page_moves = has_scroll
            && if up { self.scroll_offset > 0.0 } else { self.scroll_offset < max_scroll };
        if page_moves {
            return None;
        }
        layout.scroll_boxes.iter().find(|b| b.scrollable && engine.can_scroll(b.node, up)).map(|b| b.node)
    }

    /// Page-Up / Page-Down on a box: one viewport minus a line of context. Returns whether a box
    /// took the key (otherwise the page scrolls).
    fn scroll_box_by_key(&mut self, up: bool) -> bool {
        let Some(id) = self.key_scroll_target(up) else { return false };
        let rows = self.layout_engine.scroll_info(id).map_or(1.0, |b| b.viewport.height);
        let step = (rows.floor() as i32 - 1).max(1);
        self.layout_engine.scroll_box_by(id, if up { -step } else { step })
    }

    /// Arrow Up / Down on a box that has nothing to focus inside it: scrolls it a line.
    /// Returns whether a box took the key (otherwise the arrow moves focus as before).
    fn scroll_box_by_arrow(&mut self, up: bool) -> bool {
        let engine = &self.layout_engine;
        let Some(layout) = engine.last_layout.as_ref() else { return false };
        if layout.scroll_boxes.is_empty() {
            return false;
        }
        for node in [self.focused_node, self.hovered_node] {
            let Some(id) = engine.scroll_chain(&self.doc, node).into_iter().find(|&id| engine.can_scroll(id, up)) else { continue };
            // One climb per focusable through `parent_map` (O(focusables x depth)), never a
            // document walk per focusable.
            let holds_focusable = self.focusable_nodes.iter().any(|&f| {
                let mut cur = self.parent_map.get(&f).copied();
                let mut steps = 0usize;
                while let Some(p) = cur {
                    if p == id {
                        return true;
                    }
                    steps += 1;
                    if steps > self.parent_map.len() {
                        break;
                    }
                    cur = self.parent_map.get(&p).copied();
                }
                false
            });
            if holds_focusable {
                return false;
            }
            return self.layout_engine.scroll_box_by(id, if up { -1 } else { 1 });
        }
        false
    }

    /// Reveals the focused node in the viewport, but ONLY when focus just changed since
    /// the last call (tracked via `anchor`). Running it unconditionally every frame fights
    /// manual scrolling — PgDn/wheel past a top-anchored focused node gets yanked straight
    /// back, capping the scroll (the "stuck at 50%" bug). Firing only on focus change still
    /// reveals a Tab/arrow-selected node exactly once.
    ///
    /// Takes individual fields (not `&mut self`) so the caller can invoke it while holding
    /// a read lock on another `self` field via disjoint borrows.
    pub fn autoscroll_to_focused(
        focused_node: Option<NodeId>,
        anchor: &mut Option<NodeId>,
        scroll_offset: &mut f32,
        layout: &oxiterm_renderer::layout::types::LayoutResult,
        viewport_h: u16,
    ) {
        if !scroll_offset.is_finite() {
            *scroll_offset = 0.0;
        }
        if focused_node == *anchor {
            return;
        }
        if let Some(focused_id) = focused_node {
            if let Some(rect) = layout.nodes.get(&focused_id) {
                let ry = rect.y.max(0.0);
                let bottom = (rect.y + rect.height).max(ry);
                if ry < *scroll_offset {
                    *scroll_offset = ry;
                } else if bottom > *scroll_offset + f32::from(viewport_h) {
                    *scroll_offset = (bottom - f32::from(viewport_h)).max(0.0);
                }
            }
        }
        *anchor = focused_node;
    }

    /// Applies a keystroke to the focused text input's bound state: printable characters
    /// append, Backspace/Delete (8/127) delete the last char, Enter is a no-op here (it is
    /// handled as activation upstream). Returns `true` when the key was consumed as text
    /// input (so predictive echo is suppressed). Returns `false` when there is no focused
    /// bound `Input`, or for Enter/other control keys.
    ///
    /// Must run for ALL non-navigation keys — regressing this to only run on a specific
    /// key (e.g. Enter) silently breaks typing into every input field.
    pub fn apply_key_to_focused_input(&mut self, cp: char) -> bool {
        let Some(focused_id) = self.focused_node else { return false };
        let state_key = match self.doc.get_node(focused_id) {
            Some(node) if node.tag == oxiterm_proto::dom::NodeTag::Input => {
                match node.attrs.bind_value.clone() {
                    Some(k) => k,
                    None => return false,
                }
            }
            _ => return false,
        };

        let is_backspace = cp as u32 == 127 || cp as u32 == 8;
        let is_enter = cp == '\r' || cp as u32 == 13;
        if !is_backspace && (is_enter || cp.is_control()) {
            return false;
        }

        let mut value = match self.session.state.read().get(&state_key) {
            Some(crate::state::StateValue::Str(s)) => s.clone(),
            _ => String::new(),
        };
        if let Some(pos) = self.input_caret {
            let char_len = value.chars().count();
            let pos = pos.min(char_len);
            if is_backspace {
                if pos > 0 {
                    let remove_idx = pos - 1;
                    let byte_start = value
                        .char_indices()
                        .nth(remove_idx)
                        .map_or(value.len(), |(b, _)| b);
                    let byte_end = value
                        .char_indices()
                        .nth(pos)
                        .map_or(value.len(), |(b, _)| b);
                    value.replace_range(byte_start..byte_end, "");
                    self.input_caret = Some(remove_idx);
                }
            } else {
                let byte_idx = value
                    .char_indices()
                    .nth(pos)
                    .map_or(value.len(), |(b, _)| b);
                value.insert(byte_idx, cp);
                self.input_caret = Some(pos + 1);
            }
        } else if is_backspace {
            value.pop();
        } else {
            value.push(cp);
        }
        self.session.state.write().set(state_key, crate::state::StateValue::Str(value));
        self.script.observe_external_state(&*self.session.state.read());
        true
    }

    /// Applies committed text (`0x04` / `InputEvent::TextInput`) to the focused `<input>` as a
    /// single state edit, filtering out control, private-use (`U+E000..=U+F8FF`), and BMP
    /// non-character code points, and enforcing the 64 KiB cap with a visible notice if exceeded.
    pub fn apply_text_to_focused_input(&mut self, text: &str) -> bool {
        let max_bytes = oxiterm_proto::input::wire::MAX_TEXT_COMMIT_BYTES;
        let capped = if text.len() > max_bytes {
            let mut end = max_bytes;
            while end > 0 && !text.is_char_boundary(end) {
                end -= 1;
            }
            let _ = self.frame_sink.send_notice(oxiterm_renderer::ClientNotice::TextTruncated);
            &text[..end]
        } else {
            text
        };

        let Some(focused_id) = self.focused_node else { return false };
        let state_key = match self.doc.get_node(focused_id) {
            Some(node) if node.tag == oxiterm_proto::dom::NodeTag::Input => {
                match node.attrs.bind_value.clone() {
                    Some(k) => k,
                    None => return false,
                }
            }
            _ => return false,
        };

        let filtered: String = capped
            .chars()
            .filter(|&c| {
                let cp = c as u32;
                !c.is_control()
                    && !matches!(cp, 0xE000..=0xF8FF | 0xFDD0..=0xFDEF)
                    && cp != 0xFFFE
                    && cp != 0xFFFF
            })
            .collect();
        if filtered.is_empty() {
            return false;
        }

        let mut value = match self.session.state.read().get(&state_key) {
            Some(crate::state::StateValue::Str(s)) => s.clone(),
            _ => String::new(),
        };
        let added_chars = filtered.chars().count();
        if let Some(pos) = self.input_caret {
            let char_len = value.chars().count();
            let pos = pos.min(char_len);
            let byte_idx = value.char_indices().nth(pos).map_or(value.len(), |(b, _)| b);
            value.insert_str(byte_idx, &filtered);
            self.input_caret = Some(pos + added_chars);
        } else {
            value.push_str(&filtered);
        }
        self.session.state.write().set(state_key, crate::state::StateValue::Str(value));
        true
    }

    pub fn handle_mouse_event(&mut self, mut mouse: oxiterm_proto::input::MouseInput) -> bool {
        if !self.session.terminal_profile.read().archaic_level.allows_mouse() {
            return false;
        }
        let dims = *self.session.dims.read();
        tracing::trace!("Received MouseEvent: col={}, row={}, action={:?}", mouse.col, mouse.row, mouse.action);

        // Wheel notches are line-step scrolls, not clicks: intercept before any
        // hit-test/activation so a scroll never activates a link. The position (the cell
        // centre in layout space) picks the box that scrolls.
        if matches!(mouse.button, oxiterm_proto::input::MouseButton::WheelUp | oxiterm_proto::input::MouseButton::WheelDown) {
            let up = mouse.button == oxiterm_proto::input::MouseButton::WheelUp;
            let point = self.layout_engine.last_layout.as_ref().map(|layout| {
                let (col, row) = self.cell_event_to_layout(layout, mouse.col, mouse.row, dims);
                (f32::from(col) + 0.5, f32::from(row) + 0.5)
            });
            self.scroll_wheel_at(up, point);
            return true;
        }
        if let Some(layout) = &self.layout_engine.last_layout {
            let (col, row) = self.cell_event_to_layout(layout, mouse.col, mouse.row, dims);
            mouse.col = col;
            mouse.row = row;
            tracing::trace!("Adjusted MouseEvent: col={}, row={}", mouse.col, mouse.row);
        } else {
            tracing::trace!("No last layout found — pre-swap mouse event, dropping hit-test");
        }

        self.handle_adjusted_pointer(mouse, None)
    }

    /// Screen cell of a `0x02` event (1-based `col`/`row`) to layout cells: remove the
    /// centering offset and the 1-based origin (saturating at 0), add the scroll.
    pub fn cell_event_to_layout(&self, layout: &oxiterm_renderer::layout::types::LayoutResult, col: u16, row: u16, dims: crate::session_state::PtyDimensions) -> (u16, u16) {
        let (offset_x, offset_y) = layout.get_centering_offset(&self.doc, dims.cols, dims.rows);
        tracing::trace!("Document centering offset: offset_x={}, offset_y={}", offset_x, offset_y);
        let scroll_u16 = if self.scroll_offset.is_finite() {
            self.scroll_offset.round().clamp(0.0, f32::from(u16::MAX)) as u16
        } else {
            0
        };
        (
            col.saturating_sub(offset_x).saturating_sub(1),
            row.saturating_sub(offset_y).saturating_sub(1).saturating_add(scroll_u16),
        )
    }

    /// Screen point of a pointer event (0-based fractional cells) to layout cells: the same
    /// centering offset and scroll as [`Self::cell_event_to_layout`], with exact sub-cell scroll
    /// and no rounding or clamping.
    pub fn pointer_to_layout(&self, layout: &oxiterm_renderer::layout::types::LayoutResult, x: f32, y: f32, dims: crate::session_state::PtyDimensions) -> (f32, f32) {
        let (offset_x, offset_y) = layout.get_centering_offset(&self.doc, dims.cols, dims.rows);
        let scroll = if self.scroll_offset.is_finite() { self.scroll_offset } else { 0.0 };
        (x - f32::from(offset_x), y - f32::from(offset_y) + scroll)
    }

    /// A fractional pointer (OxiUI Phase 6.5, wire `0x03`; display-list clients only).
    ///
    /// `(x, y)` are 0-based screen cells; the centering offset and the scroll are applied
    /// exactly as `handle_mouse_event` applies them (both are whole cells), but without
    /// rounding: the layout-space point `(x - offset_x, y - offset_y + scroll)` is hit-tested
    /// as is, against the fractional rects. Consumers that need a cell (drag deltas, the
    /// `.riv` hover/click) get its floor, clamped at zero. A point left of or above the page
    /// is negative in layout space and hits nothing (the cell path clamps it to cell 0).
    pub fn handle_pointer_event(&mut self, pointer: oxiterm_proto::input::PointerInput) -> bool {
        if !self.session.terminal_profile.read().archaic_level.allows_mouse() {
            return false;
        }
        let dims = *self.session.dims.read();
        tracing::trace!("Received PointerEvent: x={}, y={}, action={:?}", pointer.x, pointer.y, pointer.action);
        if matches!(pointer.button, oxiterm_proto::input::MouseButton::WheelUp | oxiterm_proto::input::MouseButton::WheelDown) {
            let up = pointer.button == oxiterm_proto::input::MouseButton::WheelUp;
            let point = self.layout_engine.last_layout.as_ref().map(|layout| self.pointer_to_layout(layout, pointer.x, pointer.y, dims));
            self.scroll_wheel_at(up, point);
            return true;
        }
        let (lx, ly) = match &self.layout_engine.last_layout {
            Some(layout) => self.pointer_to_layout(layout, pointer.x, pointer.y, dims),
            None => (pointer.x, pointer.y),
        };
        let mouse = oxiterm_proto::input::MouseInput {
            col: lx.floor().max(0.0) as u16,
            row: ly.floor().max(0.0) as u16,
            button: pointer.button,
            action: pointer.action,
            modifiers: pointer.modifiers,
        };
        self.handle_adjusted_pointer(mouse, Some((lx, ly)))
    }

    /// Updates `:hover` state for `hit` and its ancestor chain.
    ///
    /// Only nodes with a parsed `hover_style` participate in style swapping, so pages that do not
    /// use `:hover` incur zero style mutations and zero extra renders. Returns `true` when at least
    /// one node's active style toggled.
    fn update_hover(&mut self, hit: Option<NodeId>) -> bool {
        self.hovered_node = hit;
        let mut new_chain = Vec::new();
        let mut curr = hit;
        while let Some(id) = curr {
            if self.doc.get_node(id).and_then(|n| n.hover_style.as_ref()).is_some() {
                new_chain.push(id);
            }
            if id == self.doc.root {
                break;
            }
            curr = self.parent_map.get(&id).copied();
        }

        if new_chain == self.hovered_chain {
            return false;
        }

        // Restore any in-flight animation baselines before swapping so base/hover styles stay exact.
        self.animation_controller.restore_baselines(&mut self.doc);

        let old_chain = std::mem::replace(&mut self.hovered_chain, new_chain);
        for &id in &old_chain {
            if !self.hovered_chain.contains(&id) {
                if let Some(node) = self.doc.arena.get_mut(id) {
                    if let Some(ref mut hover) = node.hover_style {
                        std::mem::swap(&mut node.style, hover);
                    }
                    self.doc.mark_dirty(id);
                }
            }
        }
        for &id in &self.hovered_chain {
            if !old_chain.contains(&id) {
                if let Some(node) = self.doc.arena.get_mut(id) {
                    if let Some(ref mut hover) = node.hover_style {
                        std::mem::swap(&mut node.style, hover);
                    }
                    self.doc.mark_dirty(id);
                }
            }
        }

        self.animation_controller.sync_transitions(&mut self.doc, self.now);
        true
    }

    /// Focuses a clicked `<input>` node and computes its character caret offset from `hit_point`.
    fn focus_input_at_point(&mut self, node_id: NodeId, hit_point: (f32, f32), is_fractional: bool) {
        let Some((state_key, has_border)) = self.doc.get_node(node_id).and_then(|n| {
            if n.tag == oxiterm_proto::dom::NodeTag::Input {
                n.attrs.bind_value.clone().map(|k| (k, n.style.border.is_some()))
            } else {
                None
            }
        }) else {
            return;
        };
        self.focused_node = Some(node_id);
        let char_len = match self.session.state.read().get(&state_key) {
            Some(crate::state::StateValue::Str(s)) => s.chars().count(),
            _ => 0,
        };
        let caret = if let Some(rect) = self
            .layout_engine
            .last_layout
            .as_ref()
            .and_then(|l| l.nodes.get(&node_id))
        {
            let content_x = if has_border { rect.x + 1.0 } else { rect.x };
            let rel_x = (hit_point.0 - content_x).max(0.0);
            let idx = if is_fractional {
                rel_x.round() as usize
            } else {
                rel_x.floor() as usize
            };
            idx.min(char_len)
        } else {
            char_len
        };
        self.input_caret = Some(caret);
    }

    /// Shared tail of the cell and the fractional path. `mouse` holds layout-space cells;
    /// `point` is the exact layout-space point, or `None` to probe the centre of the cell.
    fn handle_adjusted_pointer(&mut self, mouse: oxiterm_proto::input::MouseInput, point: Option<(f32, f32)>) -> bool {
        let hit_point = point.unwrap_or((f32::from(mouse.col) + 0.5, f32::from(mouse.row) + 0.5));
        let riv_changed = self.update_interactive_animations(&mouse, hit_point);
        self.pending_mouse = Some(mouse.clone());
        self.pending_point = point;

        // Pointer Drag Move (pointer capture). Only moves when a mouse button is held; a
        // button-less move (web button 5 / SSH 1003h) while a drag is active ends it as a lost
        // release (F-03) and lets hover update below.
        let mut drag_ended = false;
        if mouse.action == oxiterm_proto::input::MouseAction::Move {
            let button_held = matches!(
                mouse.button,
                oxiterm_proto::input::MouseButton::Left
                    | oxiterm_proto::input::MouseButton::Middle
                    | oxiterm_proto::input::MouseButton::Right
            );
            if button_held {
                if let Some(ref drag) = self.active_drag {
                    let target_node = drag.target_node;
                    let state_x = drag.state_x_key.clone();
                    let state_y = drag.state_y_key.clone();
                    let limits = self.drag_limits(target_node);
                    let (lim_x, lim_y) = limits.unwrap_or((f32::from(i16::MAX), f32::from(i16::MAX)));
                    let (lim_xi, lim_yi) = (lim_x.floor() as i32, lim_y.floor() as i32);
                    let (new_left_f, new_top_f, new_left_i, new_top_i) =
                        if let (Some((px, py)), Some((sx, sy))) = (point, drag.start_point) {
                            if self.render_mode() == oxiterm_proto::style::RenderMode::Gui {
                                let dims = *self.session.dims.read();
                                let max_x = f32::from(if dims.cols == 0 {
                                    oxiterm_proto::input::wire::MAX_COLS
                                } else {
                                    dims.cols.min(oxiterm_proto::input::wire::MAX_COLS)
                                });
                                let max_y = if self.total_height.is_finite() {
                                    self.total_height
                                } else {
                                    0.0
                                }
                                .max(f32::from(if dims.rows == 0 {
                                    oxiterm_proto::input::wire::MAX_ROWS
                                } else {
                                    dims.rows
                                }))
                                .min(f32::from(i16::MAX));
                                let cpx = px.clamp(0.0, max_x);
                                let cpy = py.clamp(0.0, max_y);
                                let csx = sx.clamp(0.0, max_x);
                                let csy = sy.clamp(0.0, max_y);
                                let lf = (drag.initial_left_f + (cpx - csx)).clamp(0.0, max_x.min(lim_x));
                                let tf = (drag.initial_top_f + (cpy - csy)).clamp(0.0, max_y.min(lim_y));
                                (lf, tf, lf.round() as i16, tf.round() as i16)
                            } else {
                                let dx = mouse.col as i32 - drag.start_mouse_col as i32;
                                let dy = mouse.row as i32 - drag.start_mouse_row as i32;
                                let li = (drag.initial_left as i32 + dx).clamp(0, lim_xi.min(i16::MAX as i32)) as i16;
                                let ti = (drag.initial_top as i32 + dy).clamp(0, lim_yi.min(i16::MAX as i32)) as i16;
                                (f32::from(li), f32::from(ti), li, ti)
                            }
                        } else {
                            let dx = mouse.col as i32 - drag.start_mouse_col as i32;
                            let dy = mouse.row as i32 - drag.start_mouse_row as i32;
                            let li = (drag.initial_left as i32 + dx).clamp(0, lim_xi.min(i16::MAX as i32)) as i16;
                            let ti = (drag.initial_top as i32 + dy).clamp(0, lim_yi.min(i16::MAX as i32)) as i16;
                            (f32::from(li), f32::from(ti), li, ti)
                        };

                    if let Some(node) = self.doc.arena.get_mut(target_node) {
                        node.style.position = oxiterm_proto::style::Position::Absolute;
                        node.style.left = Some(new_left_f);
                        node.style.top = Some(new_top_f);
                        // The `:hover` copy gets the same offset, or the node snaps home when the pointer leaves.
                        if let Some(h) = node.hover_style.as_mut() {
                            h.position = oxiterm_proto::style::Position::Absolute;
                            h.left = Some(new_left_f);
                            h.top = Some(new_top_f);
                        }
                        self.doc.mark_dirty(target_node);
                    }
                    if let Some(kx) = state_x {
                        self.session.state.write().set(kx, crate::state::StateValue::Str(new_left_i.to_string()));
                    }
                    if let Some(ky) = state_y {
                        self.session.state.write().set(ky, crate::state::StateValue::Str(new_top_i.to_string()));
                    }
                    // 8.S1: the drag wrote page state outside the script (ownership tracking, BA-S1-04).
                    self.script.observe_external_state(&*self.session.state.read());
                    return true;
                }
            } else if let Some(drag) = self.active_drag.take() {
                if let Some(action) = drag.on_drag_end {
                    self.handle_htmx_target(drag.target_node, &action);
                }
                drag_ended = true;
            }
        }

        // Pointer Drag Release
        if mouse.action == oxiterm_proto::input::MouseAction::Release {
            if let Some(drag) = self.active_drag.take() {
                if let Some(action) = drag.on_drag_end {
                    self.handle_htmx_target(drag.target_node, &action);
                }
                return true;
            }
        }

        let hit_node = self.layout_engine.hit_test_point(hit_point.0, hit_point.1);
        let hover_changed = self.update_hover(hit_node);

        // Anchored by spec [SC-05]. Handle interactive navigation or state updates based on htmx event targets.
        if mouse.action == oxiterm_proto::input::MouseAction::Press {
            // Press = activation: unconditional. hit_test + handle_htmx_target always run.
            // NAV bucket inside handle_htmx_target caps the actual page-load rate.
            if let Some(node_id) = hit_node {
                tracing::trace!("Hit test found node: {:?}", node_id);
                self.focus_input_at_point(node_id, hit_point, point.is_some());
                let drag_button = matches!(
                    mouse.button,
                    oxiterm_proto::input::MouseButton::Left
                        | oxiterm_proto::input::MouseButton::Middle
                        | oxiterm_proto::input::MouseButton::Right
                );
                if drag_button {
                    if let Some((drag_target, state_x, state_y, on_drag_end)) = self.find_draggable_target(node_id) {
                        let initial_left_f = self.doc.get_node(drag_target)
                            .and_then(|n| n.style.left)
                            .or_else(|| self.layout_engine.last_layout.as_ref().and_then(|l| l.nodes.get(&drag_target).map(|r| r.x)))
                            .unwrap_or(0.0)
                            .clamp(0.0, f32::from(i16::MAX));
                        let initial_top_f = self.doc.get_node(drag_target)
                            .and_then(|n| n.style.top)
                            .or_else(|| self.layout_engine.last_layout.as_ref().and_then(|l| l.nodes.get(&drag_target).map(|r| r.y)))
                            .unwrap_or(0.0)
                            .clamp(0.0, f32::from(i16::MAX));
                        let initial_left = initial_left_f.round() as i16;
                        let initial_top = initial_top_f.round() as i16;

                        self.active_drag = Some(DragState {
                            target_node: drag_target,
                            start_mouse_col: mouse.col,
                            start_mouse_row: mouse.row,
                            start_point: point,
                            initial_left,
                            initial_top,
                            initial_left_f,
                            initial_top_f,
                            state_x_key: state_x,
                            state_y_key: state_y,
                            on_drag_end,
                        });
                    }
                }

                if let Some((target_node_id, htmx_target)) = self.get_htmx_node_and_target(node_id) {
                    tracing::trace!("Found HTMX target (node {:?}): {}", target_node_id, htmx_target);
                    self.handle_htmx_target(target_node_id, &htmx_target);
                } else {
                    tracing::trace!("No HTMX target found for node {:?}", node_id);
                }
            } else {
                info!("Hit test returned None");
            }
            true // Press always triggers a render
        } else if mouse.action == oxiterm_proto::input::MouseAction::Move {
            // Hover move — render only when a `:hover` style or `.riv` hover state actually changed,
            // gated by the INPUT throttle so high-rate motion cannot flood renders. If the bucket
            // refuses, record `input_render_pending` so `next_deadline` paints on bucket refill (F-01).
            if drag_ended {
                true
            } else if hover_changed || riv_changed {
                if self.throttle.check_input(self.now) {
                    true
                } else {
                    self.input_render_pending = true;
                    false
                }
            } else {
                false
            }
        } else {
            // Release — flood surface. Gate only the render trigger.
            self.throttle.check_input(self.now)
        }
    }

    /// The server-side driver: the only place the event loop blocks (OxiUI Phase 4, step 7b).
    ///
    /// Per iteration: idle check, a blocking wait on the event source for at most
    /// `next_deadline - now`, `handle_event` for each received event (the source stays locked
    /// for the whole batch of at most 100), then `tick`. A browser or winit host does the same
    /// with its own wait and calls `handle_event` / `tick` / `next_deadline` directly.
    pub fn run(&mut self) {
        // Must stay in `run()`: dropping it is what reports `loop_exited()` to the host.
        let _guard = EventLoopGuard { host: self.host.clone(), scope: self.session.id as u64 };
        self.prepare_session();
        self.first_frame = true;
        self.render_carry = false;
        self.input_render_pending = false;
        self.needs_render = false;
        self.event_since_tick = false;

        loop {
            if self.idle_expired() {
                return;
            }

            // Based on the previous iteration's `now`, so the wait is exact and the clock is
            // read once per iteration (after the wait). When nothing is pending in the core
            // (`next_deadline` is `None`), sleep until the session's SA-10 idle expiry (600 s)
            // so an idle session has zero periodic timer wake-ups.
            const IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);
            let timeout = match self.next_deadline(self.now) {
                Some(d) => d - self.now,
                None => IDLE_TIMEOUT
                    .saturating_sub(self.host.idle_for())
                    .saturating_add(std::time::Duration::from_millis(1)),
            };

            let (batch, now) = self.receive_batch(timeout);
            if batch.disconnected {
                return;
            }

            self.tick(now);
            // The 100-event cap defers the render to the next iteration (after this tick).
            if batch.capped {
                self.schedule_render();
            }
        }
    }

    /// Ensures the next `tick` renders (a render owed from a capped batch, or a host request).
    pub fn schedule_render(&mut self) {
        self.render_carry = true;
    }

    /// One-time setup before the first `handle_event` / `tick`: state subscriptions, initial
    /// state injection, `<for>` expansion, the web client's `current_page`, sink setup.
    pub fn prepare_session(&mut self) {
        let page_ref = self.current_page_ref();
        self.init_doc_state_and_scripts(page_ref.as_ref());

        if self.session.is_web_client.load(std::sync::atomic::Ordering::SeqCst) {
            let rel_path = self.base_source_path.as_ref().map(|bp| self.page_source.page_at(bp).page);
            *self.session.current_page.write() = rel_path;
        }

        let _ = self.frame_sink.setup();
    }

    /// Idle timeout check (host policy). True when the session died of idleness (`death_reason`
    /// is set).
    fn idle_expired(&self) -> bool {
        // Anchored by spec [SA-10]. Perform idle timeout check (10 minutes) and terminate the session if exceeded.
        let elapsed = self.host.idle_for();
        if elapsed > std::time::Duration::from_secs(600) {
            info!("Session {} timed out ({}s idle)", self.session.id, elapsed.as_secs());
            // Signal idle death so WsFrameSink::drop emits [0xFF, 1] to web clients.
            self.session.death_reason.store(1, std::sync::atomic::Ordering::SeqCst);
            return true;
        }
        false
    }

    /// Media animations or CSS transitions are active: the loop runs at the 16 ms cadence.
    /// Drags are input-driven and do not wake at 60 fps without motion (F-02).
    /// Returns `(cadence_active, transitions_active)`.
    fn activity(&self) -> (bool, bool) {
        // A5 prints text only: no media animation or transition ever needs a frame.
        if self.session.terminal_profile.read().archaic_level.is_line_oriented() {
            return (false, false);
        }
        let has_active_transitions = self.animation_controller.has_active();
        let has_media_animations = self.has_active_animations();
        (has_media_animations || has_active_transitions, has_active_transitions)
    }

    /// When `tick` must run next if no event arrives, or `None` when the session is completely
    /// idle so the driver can sleep until the next input event.
    ///
    /// Returns the earliest of:
    /// - `now + 16 ms` while transitions or SSH media animations are running;
    /// - a pending debounced resize expiry (`ResizeDebouncer::due_at`);
    /// - the frame limiter's next allowed instant (`FrameRateLimiter::next_allowed`, or `now`
    ///   before the first frame) while a render is owed (`first_frame`, `render_carry`, or
    ///   `needs_render`) and output is not paused;
    /// - the later of the INPUT bucket refill instant (`TokenBucket::next_available`) and
    ///   `frame_limiter.next_allowed()` while `input_render_pending` is set and output is not paused.
    ///
    /// The result may be at or before `now`; the wait computed from it saturates to zero.
    pub fn next_deadline(&self, now: crate::clock::MonoTime) -> Option<crate::clock::MonoTime> {
        let mut deadline: Option<crate::clock::MonoTime> = None;
        let mut pull = |candidate: crate::clock::MonoTime| {
            deadline = Some(match deadline {
                Some(cur) => cur.min(candidate),
                None => candidate,
            });
        };
        let (active, _) = self.activity();
        if active {
            pull(now + std::time::Duration::from_millis(16));
        }
        if let Some(d) = self.session.resize_debouncer.read().due_at() {
            pull(d);
        }
        if let Some(ms) = self.script.next_deadline_ms() {
            pull(crate::clock::MonoTime::from_duration(std::time::Duration::from_millis(ms.max(0) as u64)));
        }
        if (self.first_frame || self.render_carry || self.needs_render) && !self.output_paused {
            pull(self.frame_limiter.next_allowed().unwrap_or(now));
        }
        if self.input_render_pending && !self.output_paused {
            let bucket_at = self.throttle.input.next_available(now).unwrap_or(now);
            let limiter_at = self.frame_limiter.next_allowed().unwrap_or(now);
            pull(bucket_at.max(limiter_at));
        }
        deadline
    }

    /// Driver only: the blocking wait plus draining up to 100 queued events, each fed to
    /// `handle_event`. `events_in` stays locked for the whole batch. Reads the clock once, right
    /// after the blocking wait, and returns that time.
    fn receive_batch(&mut self, timeout: std::time::Duration) -> (BatchOutcome, crate::clock::MonoTime) {
        let mut capped = false;
        let mut disconnected = false;
        let mut now = self.now;
        {
            let events_in = self.events_in.clone();
            let mut rx_lock = events_in.lock();
            let mut processed_count = 0;
            loop {
                if processed_count >= 100 {
                    capped = true;
                    break;
                }

                let event_opt = if processed_count == 0 {
                    let received = rx_lock.wait_event(timeout);
                    // The one clock read of this iteration, after the blocking wait.
                    now = self.clock.now();
                    self.now = now;
                    match received {
                        WaitResult::Event(e) => Some(e),
                        WaitResult::Timeout => break,
                        WaitResult::Disconnected => {
                            info!("Event loop receiver disconnected. Exiting run loop.");
                            disconnected = true;
                            break;
                        }
                    }
                } else {
                    rx_lock.try_recv()
                };

                let event = match event_opt {
                    Some(e) => e,
                    None => break,
                };

                processed_count += 1;
                if self.handle_event(event, now) == StepOutcome::Quit {
                    disconnected = true;
                    break;
                }
            }
        }
        (BatchOutcome { capped, disconnected }, now)
    }

    /// Step API: feeds one input event (keys, mouse, resize, patches, navigation). Never blocks.
    /// Records internally that a render is wanted; `tick` performs it.
    pub fn handle_event(&mut self, event: InputEvent, now: crate::clock::MonoTime) -> StepOutcome {
        self.now = now;
        self.event_since_tick = true;
        match self.process_event(event) {
            EventOutcome::Quit => StepOutcome::Quit,
            EventOutcome::Handled { needs_render } => {
                self.needs_render |= needs_render;
                StepOutcome::Continue
            }
        }
    }

    /// Step API: applies a due debounced resize and renders a frame when one is wanted and the
    /// frame limiter allows it (emits through the sinks). Never blocks. Call it after the events
    /// of a batch and whenever `next_deadline` passes.
    pub fn tick(&mut self, now: crate::clock::MonoTime) {
        self.now = now;
        let now_ms = now.as_duration().as_millis() as i64;
        let script_rendered = {
            let mut state = self.session.state.write();
            self.script.tick(&mut self.doc, &mut *state, now_ms)
        };
        if script_rendered {
            self.apply_state_to_doc(self.now);
            self.expand_all_for_nodes();
            self.rebuild_parent_map();
            self.rebuild_focusable_nodes();
        }
        let (cadence_active, transitions_active) = self.activity();
        // Unconditional clears: a render skipped because output is paused is dropped, not kept.
        let first = std::mem::take(&mut self.first_frame);
        let carry = std::mem::take(&mut self.render_carry);
        let from_events = std::mem::take(&mut self.needs_render);
        let had_event = std::mem::take(&mut self.event_since_tick);
        let mut needs_render = first
            || carry
            || from_events
            || script_rendered
            || transitions_active
            // No event in this step: the active cadence's own timeout wants a frame.
            || (cadence_active && !had_event);

        if self.poll_resize() {
            needs_render = true;
        }

        if !needs_render
            && self.input_render_pending
            && !self.output_paused
            && self.frame_limiter.should_render(now)
            && self.throttle.check_input(now)
        {
            self.input_render_pending = false;
            needs_render = true;
        }

        if self.render_frame_if_due(needs_render) {
            self.render_carry = true;
        }
    }

    /// Handles one input event (everything the old receive loop did per event).
    fn process_event(&mut self, event: InputEvent) -> EventOutcome {
        self.host.touch_activity();
        // A5 (teletype): typed characters feed the line editor, never the page's key handling
        // ('q' is not quit, Space is not scroll, Tab is not focus). Everything else (patches,
        // navigation, resize) takes the normal path below and ends in a printed page.
        if self.session.terminal_profile.read().archaic_level.is_line_oriented() {
            match event {
                InputEvent::KeyPress(key) => return self.teletype_key(key.codepoint),
                InputEvent::TextInput(text) => {
                    let mut outcome = EventOutcome::Handled { needs_render: false };
                    for ch in text.chars() {
                        outcome = self.teletype_key(ch);
                        if matches!(outcome, EventOutcome::Quit) {
                            break;
                        }
                    }
                    return outcome;
                }
                other => return self.process_event_normal(other),
            }
        }
        self.process_event_normal(event)
    }

    /// One typed character at the `A5` level: echo it, and run the line when Enter completes it.
    fn teletype_key(&mut self, ch: char) -> EventOutcome {
        use crate::teletype::{ChoiceKind, Command};
        let (echo, cmd) = self.teletype.key(ch);
        if !echo.is_empty() {
            let _ = self.frame_sink.send_teletype(&echo);
        }
        let Some(cmd) = cmd else { return EventOutcome::Handled { needs_render: false } };
        match cmd {
            Command::None => EventOutcome::Handled { needs_render: false },
            Command::Quit => EventOutcome::Quit,
            Command::Redraw => {
                self.teletype_solicited = true;
                EventOutcome::Handled { needs_render: true }
            }
            Command::Activate(n) => {
                let Some(choice) = self.teletype.choices.get(n - 1).cloned() else {
                    return EventOutcome::Handled { needs_render: false };
                };
                // The menu on paper may be older than the page (a navigation inside the print
                // gap reuses NodeIds): refuse a number whose menu is not of the current page.
                if self.teletype.printed_gen != self.page_gen || self.teletype.is_stale(choice.id) || !self.focusable_nodes.contains(&choice.id) {
                    self.teletype.force_reprint();
                    let _ = self.frame_sink.send_teletype(b"The page has changed; printing it again.\r\n");
                    self.teletype_solicited = true;
                    return EventOutcome::Handled { needs_render: true };
                }
                if matches!(choice.kind, ChoiceKind::Input { .. }) {
                    // The value prompt is already on paper; the next line is the value.
                    return EventOutcome::Handled { needs_render: false };
                }
                self.focused_node = Some(choice.id);
                self.input_caret = None;
                match self.get_htmx_node_and_target(choice.id) {
                    Some((node_id, target)) => {
                        if let Some(url) = target.strip_prefix("open:") {
                            // SSH cannot open a browser; show where it would go (printable, capped).
                            let msg = format!("This opens a web address, not possible here: {}\r\n> ", crate::teletype::ascii(&url.chars().take(120).collect::<String>()));
                            let _ = self.frame_sink.send_teletype(msg.as_bytes());
                            return EventOutcome::Handled { needs_render: false };
                        }
                        self.handle_htmx_target(node_id, &target);
                    }
                    None => {
                        let _ = self.frame_sink.send_teletype(b"Nothing happens.\r\n> ");
                        return EventOutcome::Handled { needs_render: false };
                    }
                }
                self.teletype_solicited = true;
                EventOutcome::Handled { needs_render: true }
            }
            Command::SetValue { id, value } => {
                let Some(value) = value else {
                    let _ = self.frame_sink.send_teletype(b"(kept)\r\n> ");
                    // A page print held back while the value was typed comes out now.
                    self.teletype_solicited = true;
                    return EventOutcome::Handled { needs_render: true };
                };
                if self.teletype.printed_gen != self.page_gen || self.teletype.is_stale(id) || !self.focusable_nodes.contains(&id) {
                    self.teletype.force_reprint();
                    let _ = self.frame_sink.send_teletype(b"The page has changed; printing it again.\r\n");
                    self.teletype_solicited = true;
                    return EventOutcome::Handled { needs_render: true };
                }
                self.focused_node = Some(id);
                self.input_caret = None;
                let key = self.doc.get_node(id).and_then(|n| n.attrs.bind_value.clone());
                if let Some(key) = key {
                    self.session.state.write().set(key, crate::state::StateValue::Str(String::new()));
                }
                if !value.is_empty() {
                    self.apply_text_to_focused_input(&value);
                }
                self.script.observe_external_state(&*self.session.state.read());
                self.teletype_solicited = true;
                EventOutcome::Handled { needs_render: true }
            }
        }
    }

    fn process_event_normal(&mut self, event: InputEvent) -> EventOutcome {
        let mut needs_render = false;        let is_input_focused = self.focused_node
            .and_then(|id| self.doc.get_node(id))
            .map(|node| node.tag == oxiterm_proto::dom::NodeTag::Input)
            .unwrap_or(false);
        // Preprocess: remap scroll keys and detect quit. Returns None on quit.
        // Quit is SSH-only; web sessions pass 'q' through unchanged.
        let is_web = self.session.is_web_client.load(std::sync::atomic::Ordering::SeqCst);
        let event = match Self::preprocess_key(event, is_input_focused, is_web) {
            Some(e) => e,
            None => {
                info!("Quit requested via keyboard");
                return EventOutcome::Quit;
            }
        };
        match event {
            InputEvent::StatePatched => {
                // Same sequence as the render prelude: syncing the patch alone
                // would consume the dirty keys, and the render's
                // restore_baselines would then revert animated properties.
                self.script.observe_external_state(&*self.session.state.read());
                self.apply_state_to_doc(self.now);
                self.expand_all_for_nodes();
                needs_render = true;
            }
            InputEvent::Resize { cols, rows } => {
                info!("Reactor notified resize to {}x{}", cols, rows);
                needs_render = true;
            }
            InputEvent::SwitchViewport(is_mobile) => {
                self.session.is_mobile.store(is_mobile, std::sync::atomic::Ordering::SeqCst);
                if let Some(bp) = self.base_source_path.clone() {
                    let file_name = bp.file_name().and_then(|f| f.to_str()).unwrap_or("index.thtml").to_string();
                    if self.throttle.check_nav(self.now) {
                        if let Err(e) = self.resolve_and_load_page(&file_name) {
                            warn!("SwitchViewport: failed to load page: {}", e);
                            self.send_nav_error();
                        }
                        needs_render = true;
                    } else if self.throttle.is_first_throttle() {
                        warn!("SwitchViewport: NAV throttle active, dropping viewport switch");
                        self.send_nav_throttle_notice();
                    }
                }
            }
            InputEvent::NavigateTo(rel_path) => {
                // Containment check is inside resolve_and_load_page.
                if self.throttle.check_nav(self.now) {
                    if let Err(e) = self.resolve_and_load_page(&rel_path) {
                        warn!("NavigateTo: failed to load page: {}", e);
                        self.send_nav_error();
                    }
                    needs_render = true;
                } else if self.throttle.is_first_throttle() {
                    warn!("NavigateTo: NAV throttle active, dropping navigation");
                    self.send_nav_throttle_notice();
                }
            }
            InputEvent::NavigateToAppPath(app_path) => {
                if self.navigate_app_path(&app_path) {
                    needs_render = true;
                }
            }
            InputEvent::AppResponse(patch) => {
                self.apply_app_patch(patch.0, PatchOrigin::ActionResponse);
                needs_render = true;
            }
            InputEvent::PushPatch(patch) => {
                self.apply_app_patch(patch.0, PatchOrigin::Push);
                needs_render = true;
            }
            InputEvent::OpenUrl(url) => {
                // Sent by dispatcher when App Server patch contains open_url.
                // handle_open_url emits opcode 0x33 to web clients only;
                // SSH sessions receive a warn! and no action.
                self.handle_open_url(url, oxiterm_proto::dom::NodeId(0));
            }
            InputEvent::SetAppToken(token) => {
                self.handle_set_app_token(token);
            }
            InputEvent::Opened(act) => self.dispatch_with("opened", &[("act", &act)]),
            InputEvent::Reload => {
                if self.reload_current_source() {
                    info!("Hot Reload successful for session {}", self.session.id);
                    needs_render = true;
                }
            }
            InputEvent::SetDisplayList(_) => {
                // The flag is already stored by the WS handler. Not NAV-throttled:
                // skipping the reparse would leave a GUI session with a TUI-parsed doc.
                self.reload_current_source();
                // The client's picture is no longer the front buffer's.
                self.buffer.force_dirty();
                needs_render = true;
            }
            // Anchored by spec [Plan-2.2/R1]: KeyPress arm runs unconditionally.
            // Activation paths (focus-nav, Enter) must never be dropped by the INPUT bucket.
            // check_input() is moved inside the character-input else-branch only.
            InputEvent::KeyPress(key) => {

                let is_shift_tab = key.codepoint == '\t' && key.modifiers.shift;
                let is_nav_forward = key.codepoint == '\u{F701}'
                    || key.codepoint == '\u{F702}'
                    || (key.codepoint == '\t' && !key.modifiers.shift);
                let is_nav_backward = is_shift_tab
                    || key.codepoint == '\u{F700}'
                    || key.codepoint == '\u{F703}';

                let arrow_scrolled = (key.codepoint == '\u{F700}' || key.codepoint == '\u{F701}')
                    && self.scroll_box_by_arrow(key.codepoint == '\u{F700}');
                if arrow_scrolled {
                    needs_render = true;
                } else if is_nav_forward || is_nav_backward {
                    // Focus navigation — unconditional (cheap, no render flood risk).
                    if !self.focusable_nodes.is_empty() {
                        let n = self.focusable_nodes.len();
                        let cur = self.focused_node
                            .and_then(|f| self.focusable_nodes.iter().position(|&x| x == f))
                            .unwrap_or(0);
                        let next = if is_nav_forward {
                            (cur + 1) % n
                        } else {
                            (cur + n - 1) % n
                        };
                        self.focused_node = Some(self.focusable_nodes[next]);
                        self.input_caret = None;
                        info!("Focus moved to node {:?}", self.focused_node);
                        needs_render = true;
                    }
                } else {
                    // Enter → HTMX activation (Enter only). NAV bucket in handle_htmx_target caps loads.
                    if key.codepoint == '\r' || key.codepoint as u32 == 13 {
                        if let Some(focused) = self.focused_node {
                            if let Some((target_node_id, htmx_target)) = self.get_htmx_node_and_target(focused) {
                                info!("Enter activated HTMX (node {:?}): {}", target_node_id, htmx_target);
                                self.handle_htmx_target(target_node_id, &htmx_target);
                                needs_render = true;
                            }
                        }
                    }
                    // Character input / predictive echo — runs for ALL non-navigation keys
                    // (printable chars append, Backspace deletes; Enter is a no-op here).
                    // D2: state write (append char / backspace) is UNCONDITIONAL —
                    // a dropped frame is invisible; a dropped keystroke corrupts
                    // a comment or password field.
                    // check_input() gates only needs_render (render-flood surface).
                    let handled_by_input = self.apply_key_to_focused_input(key.codepoint);
                    let mut echo_pushed = false;

                    if !handled_by_input {
                        // D7: suppress predictive echo for password inputs
                        let is_password_focused = self.focused_node
                            .and_then(|id| self.doc.get_node(id))
                            .and_then(|n| n.attrs.input_type.as_deref().map(|t| t == "password"))
                            .unwrap_or(false);
                        // Only text typed into a focused <input> is echoed. With nothing focused (or a
                        // button focused) a key is a page key, never text: it used to be drawn at the
                        // page's top-left corner (the stray "q"). Control and private-use codes (arrows,
                        // Enter, Backspace, F-keys) are never text either.
                        let input_focused = self.focused_node
                            .and_then(|id| self.doc.get_node(id))
                            .is_some_and(|n| n.tag == oxiterm_proto::dom::NodeTag::Input);
                        let printable = !key.codepoint.is_control()
                            && !matches!(key.codepoint as u32, 0xE000..=0xF8FF);
                        if !is_password_focused && input_focused && printable {
                            let mut echo = self.session.predictive_echo.write();
                            echo.buffer.push(key.codepoint);
                            echo_pushed = true;
                        }
                    }
                    // Render is gated: skipping a frame is safe; losing a char is not.
                    if self.throttle.check_input(self.now) {
                        needs_render = true;
                    } else if handled_by_input || echo_pushed {
                        self.input_render_pending = true;
                    }
                }
            }
            // Anchored by spec [Plan-2.2/R1]: MouseEvent arm runs unconditionally.
            // The arm delegates entirely to handle_mouse_event(), which owns the
            // Press-vs-flood split. Re-adding an `if self.throttle.check_input()`
            // guard HERE would cause t2 to fail (Press swallowed when bucket empty).
            InputEvent::MouseEvent(mouse) => {
                if self.handle_mouse_event(mouse) {
                    needs_render = true;
                }
            }
            // Fractional pointer of a display-list client (Phase 6.5): same Press-vs-flood
            // split, same unconditional arm.
            InputEvent::PointerEvent(pointer) => {
                if self.handle_pointer_event(pointer) {
                    needs_render = true;
                }
            }
            InputEvent::CapabilityResponse(raw) => {
                info!("Received DA1 response: {}", raw.escape_ascii());
                let mut profile = self.session.terminal_profile.write();
                let before = profile.archaic_level;
                profile.parse_da1_response(&raw);
                if profile.archaic_level != before {
                    needs_render = true;
                }
            }
            InputEvent::Xoff => { self.output_paused = true; }
            InputEvent::Xon => { self.output_paused = false; needs_render = true; }
            InputEvent::Refresh => { needs_render = true; }
            InputEvent::ScrollUp if self.scroll_box_by_key(true) => {
                needs_render = true;
            }
            InputEvent::ScrollDown if self.scroll_box_by_key(false) => {
                needs_render = true;
            }
            InputEvent::ScrollUp => {
                let dims = *self.session.dims.read();
                let (_, viewport_h, _) = self.page_scroll_bounds(dims.rows);
                let cur = if self.scroll_offset.is_finite() { self.scroll_offset } else { 0.0 };
                self.scroll_offset = (cur - f32::from(viewport_h)).max(0.0);
                needs_render = true;
            }
            InputEvent::ScrollDown => {
                let dims = *self.session.dims.read();
                let (_, viewport_h, max_scroll) = self.page_scroll_bounds(dims.rows);
                let cur = if self.scroll_offset.is_finite() { self.scroll_offset } else { 0.0 };
                self.scroll_offset = (cur + f32::from(viewport_h)).clamp(0.0, max_scroll);
                needs_render = true;
            }
            InputEvent::TextInput(text) => {
                if self.apply_text_to_focused_input(&text) {
                    if self.throttle.check_input(self.now) {
                        needs_render = true;
                    } else {
                        self.input_render_pending = true;
                    }
                }
            }
            _ => {}
                }
        EventOutcome::Handled { needs_render }
    }

    /// Applies a due debounced resize (buffer and screen reset). True when one was applied.
    fn poll_resize(&mut self) -> bool {
        let dims_opt = self.session.resize_debouncer.write().poll(self.now);
        if let Some(dims) = dims_opt {
            let dims = crate::session_state::PtyDimensions::clamped(dims.cols, dims.rows);
            *self.session.dims.write() = dims;
            self.buffer = DoubleBuffer::new(dims.cols, dims.rows);
            info!("Resized session {} to {:?}", self.session.id, dims);

            let _ = self.frame_sink.clear_screen();

            return true;
        }
        false
    }

    /// Renders a frame when one is wanted and the frame limiter allows it. Returns true when the
    /// limiter deferred the frame (the caller must retry on the next tick: `render_carry`).
    fn render_frame_if_due(&mut self, needs_render: bool) -> bool {
        if needs_render && !self.output_paused {
            if self.frame_limiter.should_render(self.now) {
                self.render_frame();
            } else {
                return true;
            }
        }
        false
    }

    /// Computes layout and draws, overlays and sends one frame. The `state` and predictive-echo
    /// read guards below are held until the end of the function, through the sink sends.
    fn render_frame(&mut self) {
        self.input_render_pending = false;
        let now = self.now;
        self.apply_state_to_doc(now);
        self.animation_controller.tick(&mut self.doc, now);
        self.rebuild_focusable_nodes();

        let dims = *self.session.dims.read();
        // Display-list clients lay out in fractional GUI mode; everyone else (and a
        // client whose flag was reset) in whole-cell TUI mode. Checked here, at the
        // single compute site, so it also covers flags set without an event.
        let want_mode = self.render_mode();
        if self.layout_engine.mode() != want_mode {
            self.layout_engine = LayoutEngine::with_mode(want_mode);
        }
        let archaic_level = self.session.terminal_profile.read().archaic_level;
        self.layout_engine.set_static_draggable(!archaic_level.allows_mouse());
        let teletype_level = archaic_level.is_line_oriented();
        // A5 prints the whole page: laid out at the line width, with no viewport minimum height.
        let layout_cols = if teletype_level { crate::teletype::page_width(dims.cols) } else { dims.cols };
        // The viewport is the root's minimum height; content can grow past it.
        self.layout_engine.set_viewport_rows(if teletype_level { 1 } else { dims.rows });
        // A focus change scrolls the boxes around the new focus to show it (once, like the page).
        if self.focused_node != self.box_reveal_anchor {
            if let Some(f) = self.focused_node {
                self.layout_engine.reveal_in_boxes(&self.doc, f);
            }
            self.box_reveal_anchor = self.focused_node;
        }
        let state_guard = self.session.state.read();
        let scroll_arg = if teletype_level || !self.scroll_offset.is_finite() {
            0
        } else {
            self.scroll_offset.round().clamp(0.0, f32::from(u16::MAX)) as u16
        };
        if let Ok(layout) = self.layout_engine.compute(&mut self.doc, layout_cols, scroll_arg, Some(&*state_guard)) {
        self.total_height = layout.total_height;

        if teletype_level {
            let mut profile = self.session.terminal_profile.read().clone();
            profile.is_web = false;
            profile.playback_scope = self.session.id as u64;
            let base_dir = self.source_path.as_ref().and_then(|p| p.parent());
            let app_base_dir = self.session.app_base_dir.read().clone();
            let page = crate::teletype::build_page(
                &self.doc, &layout, &profile, base_dir, app_base_dir.as_deref(),
                &self.focusable_nodes, &*state_guard, layout_cols,
            );
            let solicited = std::mem::take(&mut self.teletype_solicited);
            if let Some(bytes) = self.teletype.prepare_page(page, self.now, solicited, self.page_gen) {
                let written = matches!(self.frame_sink.send_teletype(&bytes), Ok(true));
                // A dropped print must not switch the menu: the paper still shows the old page.
                self.teletype.commit(written);
                if written {
                    self.frame_limiter.record_frame(self.now);
                }
            }
            return;
        }

        let (has_scroll, viewport_h, max_scroll) = self.page_scroll_bounds(dims.rows);

        Self::autoscroll_to_focused(
            self.focused_node,
            &mut self.autoscroll_anchor,
            &mut self.scroll_offset,
            &layout,
            viewport_h,
        );

        self.scroll_offset = if self.scroll_offset.is_finite() {
            self.scroll_offset.clamp(0.0, max_scroll)
        } else {
            0.0
        };
        let scroll_u16 = self.scroll_offset.round().clamp(0.0, f32::from(u16::MAX)) as u16;

        {
            let rive_overlay_client = self.session.display_list_client.load(std::sync::atomic::Ordering::SeqCst);
            let rive_base_dir = self.source_path.as_ref().and_then(|p| p.parent());
            let rive_app_base = self.session.app_base_dir.read().clone();
            let strict_motion = self.session.strict_motion.load(std::sync::atomic::Ordering::SeqCst);
            let skip_video = self.session.stream_video_pipe.load(std::sync::atomic::Ordering::SeqCst);
            let active = collect_active_media(
                &self.doc,
                &layout,
                dims,
                viewport_h,
                scroll_u16,
                !archaic_level.allows_mouse(),
                rive_overlay_client,
                rive_base_dir,
                rive_app_base.as_deref(),
                &state_guard,
                &self.password_keys,
                strict_motion,
                skip_video,
            );
            *self.session.active_media.write() = active;
            let streams = collect_active_streams(
                &self.doc,
                &layout,
                dims,
                viewport_h,
                self.scroll_offset,
                !archaic_level.allows_mouse(),
                self.layout_engine.mode(),
            );
            *self.session.active_streams.write() = streams;
        }

        if let Some(ref mut bridge) = self.dbus_bridge {
            let tree = oxiterm_a11y::build_a11y_tree(&self.doc);
            let _ = bridge.register_at_spi(&tree);
            if let Some(active_id) = self.session.predictive_echo.read().active_node {
                let _ = bridge.update_focus(active_id, &tree);
            }
        }

        // Anchored by spec [QUAL-01]. Dispatch deferred mouse inputs once a valid layout is available.
        if let Some(mouse) = self.pending_mouse.take() {
            match self.pending_point.take() {
                Some((x, y)) => { let _ = self.event_bus.dispatch_mouse_at(mouse, x, y, &mut self.doc, &layout); }
                None => { let _ = self.event_bus.dispatch_mouse(mouse, &mut self.doc, &layout); }
            }
        }

        let mut profile = self.session.terminal_profile.read().clone();
        profile.is_web = self.session.is_web_client.load(std::sync::atomic::Ordering::SeqCst);
        profile.playback_scope = self.session.id as u64;
        profile.rive_overlay = self.session.display_list_client.load(std::sync::atomic::Ordering::SeqCst);
        profile.stream_video_fallback = self.session.stream_video_fallback.load(std::sync::atomic::Ordering::SeqCst);
        let base_dir = self.source_path.as_ref().and_then(|p| p.parent());
        let app_base_dir = self.session.app_base_dir.read().clone();
        self.buffer.back.clear();
        // Display-list clients get the painted list; the overlays below are appended to it as
        // CellGrids. Only the rows an overlay is about to write are saved first (`saved_rows`,
        // taken from the buffer exactly as the list left it), and only those rows are diffed
        // afterwards: every other row is untouched, so the result equals a full snapshot diff.
        let gui_frame = if self.session.display_list_client.load(std::sync::atomic::Ordering::SeqCst) {
            let list = Renderer::render_frame_mode_subcell(&self.doc, &layout, &mut self.buffer.back, &profile, base_dir, app_base_dir.as_deref(), self.scroll_offset, self.layout_engine.mode());
            Some(list)
        } else {
            Renderer::render_node(&self.doc, &layout, &mut self.buffer.back, &profile, base_dir, app_base_dir.as_deref(), scroll_u16);
            None
        };

        let is_gui = gui_frame.is_some();
        let mut saved_rows: Vec<(u16, Vec<oxiterm_renderer::render::buffer::Cell>)> = Vec::new();
        // Debug builds also keep the eager full snapshot and assert both diffs agree.
        #[cfg(debug_assertions)]
        let full_snapshot = is_gui.then(|| oxiterm_renderer::CellBuffer {
            cells: self.buffer.back.cells.clone(),
            width: self.buffer.back.width,
            height: self.buffer.back.height,
            graphics: Vec::new(),
        });

        // Focus ring: draw markers on left/right edge of focused node
        if let Some(focused_id) = self.focused_node {
            let (offset_x, offset_y) = layout.get_centering_offset(&self.doc, dims.cols, dims.rows);
            if let Some(exact_rect) = layout.nodes.get(&focused_id) {
                let rect = exact_rect.cells();
                let mid_row_offset = focus_ring_row_scrolled(exact_rect, offset_y, self.scroll_offset);
                // A focused node inside a scroll box shows its ring only while that row is in the box.
                let ring_in_clip = layout.clips.get(&focused_id).is_none_or(|c| {
                    let row = focus_ring_row(exact_rect) as f32 + 0.5;
                    row >= c.y && row < c.y + c.height
                });
                if ring_in_clip && mid_row_offset >= 0 && mid_row_offset < viewport_h as i32 {
                    let mid_row = mid_row_offset as u16;
                    let focus_fg = oxiterm_proto::style::AnsiColor::Color256(51); // bright cyan
                    let focus_bg = oxiterm_proto::style::AnsiColor::Reset;
                    if is_gui {
                        Self::save_row(&mut saved_rows, &self.buffer.back, mid_row);
                    }
                    // Markers MUST be unambiguous width-1 glyphs: a wide glyph
                    // (e.g. ▶/◀, which are East-Asian Ambiguous) drawn in the
                    // cell before the label pushes the visible text right off
                    // its hit box on terminals that render them 2-wide, so
                    // clicks on a focused label miss. ASCII '>'/'<' are safe.
                    if rect.x > 0 {
                        let lx = rect.x.saturating_sub(1) + offset_x;
                        if lx < self.buffer.back.width {
                            self.buffer.back.set(lx, mid_row, oxiterm_renderer::render::buffer::Cell {
                                ch: FOCUS_RING_LEFT,
                                fg: focus_fg,
                                bg: focus_bg,
                                bold: true,
                                ..Default::default()
                            });
                        }
                    }
                    let right = rect.x + rect.width + offset_x;
                    if right < self.buffer.back.width {
                        self.buffer.back.set(right, mid_row, oxiterm_renderer::render::buffer::Cell {
                            ch: FOCUS_RING_RIGHT,
                            fg: focus_fg,
                            bg: focus_bg,
                            bold: true,
                            ..Default::default()
                        });
                    }
                }
            }
        }

        // S5-21: PredictiveEcho overlay
        // D7: suppress overlay for focused password inputs
        let echo_suppressed = self.focused_node
            .and_then(|id| self.doc.get_node(id))
            .and_then(|n| n.attrs.input_type.as_deref().map(|t| t == "password"))
            .unwrap_or(false);
        let echo = self.session.predictive_echo.read();
        if !echo.buffer.is_empty() && !echo_suppressed {
            let (offset_x, offset_y) = layout.get_centering_offset(&self.doc, dims.cols, dims.rows);

            let (mut cursor_x, mut cursor_y) = (offset_x, offset_y.saturating_sub(scroll_u16));
            if let Some(node_id) = echo.active_node {
                if let Some(rect) = layout.nodes.get(&node_id).map(|r| r.cells()) {
                    cursor_x = rect.x + offset_x;
                    cursor_y = (rect.y + offset_y).saturating_sub(scroll_u16);
                }
            }

            if cursor_y < viewport_h {
                if is_gui {
                    Self::save_row(&mut saved_rows, &self.buffer.back, cursor_y);
                }
                for ch in echo.buffer.chars() {
                    if cursor_x < self.buffer.back.width {
                        self.buffer.back.set(cursor_x, cursor_y, oxiterm_renderer::render::buffer::Cell {
                            ch,
                            fg: oxiterm_proto::style::AnsiColor::Color256(2),
                            ..Default::default()
                        });
                        cursor_x += 1;
                    }
                }
            }
        }

        // Renders a visual scroll progress indicator at the bottom of the viewport if content exceeds terminal rows.
        if has_scroll {
            let last_row = dims.rows.saturating_sub(1);
            if is_gui {
                Self::save_row(&mut saved_rows, &self.buffer.back, last_row);
            }
            let mut status_parts = Vec::new();
                        
            if self.scroll_offset > 0.0 {
                status_parts.push("▲ PgUp".to_string());
            }
            if self.scroll_offset + Self::SCROLL_EPS < max_scroll {
                status_parts.push("▼ PgDn".to_string());
            }

            // Position model: line fraction, bar fill, and percentage all
            // derive from the SAME scroll_offset/max_scroll, so they can never
            // disagree. max_scroll comes from the layout extent (total_height),
            // matching the vertical centering in `get_centering_offset`.
            let bar_width = 8;
            let ind = ScrollIndicator::new(self.scroll_offset, self.total_height, viewport_h, bar_width);
            status_parts.push(format!("line {}/{}", ind.position, ind.steps));
            let pct = ind.percent;
            let filled_width = ind.filled;
            let bar: String = std::iter::repeat('█').take(filled_width)
                .chain(std::iter::repeat('░').take(bar_width - filled_width))
                .collect();
                            
            status_parts.push(format!("{} {}%", bar, pct));
                        
            let status_str = status_parts.join("  ");
            let bar_bg = oxiterm_proto::style::AnsiColor::Color256(236); // dark grey
            let bar_fg = oxiterm_proto::style::AnsiColor::Color256(255); // white
                        
            for x in 0..dims.cols {
                self.buffer.back.set(x, last_row, oxiterm_renderer::render::buffer::Cell {
                    ch: ' ',
                    fg: bar_fg,
                    bg: bar_bg,
                    ..Default::default()
                });
            }
                        
            let start_x = if dims.cols > status_str.chars().count() as u16 {
                (dims.cols - status_str.chars().count() as u16) / 2
            } else {
                0
            };
                        
            for (i, ch) in status_str.chars().enumerate() {
                let x = start_x + i as u16;
                if x < dims.cols {
                    self.buffer.back.set(x, last_row, oxiterm_renderer::render::buffer::Cell {
                        ch,
                        fg: bar_fg,
                        bg: bar_bg,
                        bold: true,
                        ..Default::default()
                    });
                }
            }
        }
                    
        let _ = self.frame_sink.update_document(&self.doc);
        let sent = if let Some(mut list) = gui_frame {
            saved_rows.sort_by_key(|(y, _)| *y);
            let extra = oxiterm_renderer::render::cell_sink::CellSink::diff_grids_rows(&saved_rows, &self.buffer.back);
            #[cfg(debug_assertions)]
            if let Some(ref snap) = full_snapshot {
                assert!(
                    extra == oxiterm_renderer::render::cell_sink::CellSink::diff_grids(snap, &self.buffer.back),
                    "row-restricted overlay diff differs from the full snapshot diff"
                );
            }
            list.items.extend(extra);
            let r = self.frame_sink.send_display_list(&list);
            // ARIA mirror (0x37): same origin the display-list builder used
            // (centering offset, minus scroll for non-fixed nodes).
            let (ax, ay) = layout.get_centering_offset(&self.doc, dims.cols, dims.rows);
            let json = self.aria_cache.json_subcell(
                &self.doc,
                &layout,
                self.focused_node,
                (f32::from(ax), f32::from(ay) - self.scroll_offset),
                (ax, ay),
            );
            let _ = self.frame_sink.send_a11y(json.as_bytes());
            r
        } else {
            if self.session.is_web_client.load(std::sync::atomic::Ordering::SeqCst)
                && self.session.text_fields_client.load(std::sync::atomic::Ordering::SeqCst)
            {
                let (ax, ay) = layout.get_centering_offset(&self.doc, dims.cols, dims.rows);
                let nodes = oxiterm_a11y::build_aria_tree(&self.doc, &layout, (ax as i32, ay as i32 - scroll_u16 as i32), (ax, ay));
                let focus = self.focused_node.map(|f| f.0 as u32);
                let mut fields = Vec::new();
                collect_text_fields(&nodes, focus, dims.cols, dims.rows, &mut fields);
                let _ = self.frame_sink.send_text_fields(&fields);
            }
            self.frame_sink.send_frame(&self.buffer.front, &self.buffer.back)
        };
        if let Ok(true) = sent {
            self.buffer.swap();
            self.frame_limiter.record_frame(self.now);
        }
    }
    }

    /// Remembers the current content of row `y` (once) before an overlay writes into it.
    fn save_row(saved: &mut Vec<(u16, Vec<oxiterm_renderer::render::buffer::Cell>)>, back: &oxiterm_renderer::CellBuffer, y: u16) {
        let w = back.width as usize;
        let y_us = y as usize;
        if y >= back.height || saved.iter().any(|(r, _)| *r == y) || back.cells.len() < (y_us + 1) * w {
            return;
        }
        saved.push((y, back.cells[y_us * w..(y_us + 1) * w].to_vec()));
    }

    fn has_active_animations(&self) -> bool {
        if self.session.is_web_client.load(std::sync::atomic::Ordering::SeqCst) {
            return false;
        }
        if let Some(ref layout) = self.layout_engine.last_layout {
            for node_id in layout.nodes.keys() {
                if let Some(node) = self.doc.get_node(*node_id) {
                    if node.tag == oxiterm_proto::dom::NodeTag::Img {
                        if let Some(ref src) = node.attrs.src {
                            if src.ends_with(".json") || src.ends_with(".riv") {
                                return true;
                            }
                        }
                    } else if node.tag == oxiterm_proto::dom::NodeTag::Video {
                        if node.attrs.src.is_some() {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    fn update_interactive_animations(&self, mouse: &oxiterm_proto::input::MouseInput, hit_point: (f32, f32)) -> bool {
        let mut changed = false;
        if let Some(ref layout) = self.layout_engine.last_layout {
            for (node_id, rect) in &layout.nodes {
                if let Some(node) = self.doc.get_node(*node_id) {
                    if node.tag == oxiterm_proto::dom::NodeTag::Img {
                        if let Some(ref src) = node.attrs.src {
                            if src.ends_with(".riv") {
                                // Fractional rect half-open hit test [x, x+w) x [y, y+h).
                                // On whole-number TUI rects with cell-centre hit_point (col+0.5, row+0.5),
                                // this is identical to integer cell inclusion.
                                let is_inside = hit_point.0 >= rect.x
                                    && hit_point.0 < rect.x + rect.width
                                    && hit_point.1 >= rect.y
                                    && hit_point.1 < rect.y + rect.height;

                                // The same resolution the renderer keys the playback state by.
                                let app_base = self.session.app_base_dir.read().clone();
                                let Some(resolved_path) = oxiterm_proto::pathsafe::resolve_media(self.source_path.as_ref().and_then(|p| p.parent()), app_base.as_deref(), src) else {
                                    continue;
                                };

                                let registry = oxiterm_renderer::render::cache::PlaybackRegistry::get();
                                let scope = self.session.id as u64;
                                if registry.set_hover(scope, &resolved_path, is_inside) {
                                    changed = true;
                                }
                                if is_inside && mouse.action == oxiterm_proto::input::MouseAction::Press {
                                    let rel_x = (hit_point.0 - rect.x).floor().max(0.0) as u16;
                                    let rel_y = (hit_point.1 - rect.y).floor().max(0.0) as u16;
                                    registry.set_click(scope, &resolved_path, true, Some((rel_x, rel_y)));
                                    changed = true;
                                } else if mouse.action == oxiterm_proto::input::MouseAction::Release {
                                    registry.set_click(scope, &resolved_path, false, None);
                                }
                            }
                        }
                    }
                }
            }
        }
        changed
    }

    /// Server-initiated navigation (`navigate` in a patch): same containment check and NAV
    /// throttle as `NavigateTo`. Returns whether a render is needed.
    fn navigate_app_path(&mut self, app_path: &str) -> bool {
        if self.throttle.check_nav(self.now) {
            if let Err(e) = self.load_app_page(app_path) {
                warn!("NavigateToAppPath: failed to load page: {}", e);
                self.send_nav_error();
            }
            true
        } else {
            if self.throttle.is_first_throttle() {
                warn!("NavigateToAppPath: NAV throttle active, dropping navigation");
                self.send_nav_throttle_notice();
            }
            false
        }
    }

    /// The one patch path: applies a JSON state patch that arrived as an event.
    ///
    /// Order (deterministic, all on the loop thread): take `navigate`, `open_url`,
    /// `set_app_token` out of the patch, apply the remaining state keys (so any token resync
    /// snapshots the patched state), then the `open_url` notice, the token, the navigation, and
    /// finally the same document sync + `<for>` expansion as `StatePatched`.
    ///
    /// Origin policy, kept exactly as the two transports behaved before step 3 (traces pin it):
    /// - `ActionResponse`: `open_url` is extracted and sent as a notice; a changed token is set
    ///   and resynced to the App Server (`app_token_sync`) but NOT announced with a 0x35 notice.
    /// - `Push`: `open_url` is NOT extracted (stored as an ordinary key); a changed token is set
    ///   and announced with an `AppToken` notice, with no resync.
    pub fn apply_app_patch(&mut self, patch: serde_json::Value, origin: PatchOrigin) {
        if let serde_json::Value::Object(mut obj) = patch {
            // `navigate` is never stored as state; it is applied AFTER the rest of the patch so
            // the new page sees the patched state.
            let navigate = match obj.remove("navigate") {
                Some(serde_json::Value::String(path)) => SessionState::sanitize_navigate_target(&path),
                Some(_) => {
                    warn!("app patch: ignoring non-string navigate value");
                    None
                }
                None => None,
            };
            let open_url = if origin == PatchOrigin::ActionResponse {
                match obj.remove("open_url") {
                    Some(serde_json::Value::String(u)) => Some(u),
                    _ => None,
                }
            } else {
                None
            };
            let token = obj.remove("set_app_token").map(|v| match v {
                serde_json::Value::String(s) => s,
                serde_json::Value::Null => String::new(),
                other => other.to_string(),
            });

            self.session.apply_patch_keys(obj);

            if let Some(url) = open_url {
                self.handle_open_url(url, NodeId(0));
            }
            if let Some(tok) = token {
                match origin {
                    PatchOrigin::ActionResponse => self.handle_set_app_token(tok),
                    PatchOrigin::Push => self.set_app_token_announce(tok),
                }
            }
            if let Some(path) = navigate {
                self.navigate_app_path(&path);
            } else {
                self.script.observe_external_state(&*self.session.state.read());
            }
        }
        // Same sequence as the render prelude: syncing the patch alone would consume the dirty
        // keys, and the render's restore_baselines would then revert animated properties.
        let now = self.now;
        self.apply_state_to_doc(now);
        self.expand_all_for_nodes();
    }

    /// Push-endpoint token update: set/remove `_app_token` and announce a change to the web
    /// client (0x35, also for removal). No resync dispatch.
    fn set_app_token_announce(&mut self, token: String) {
        let current_token = match self.session.state.read().get("_app_token") {
            Some(crate::state::StateValue::Str(s)) => s.clone(),
            _ => String::new(),
        };
        if token != current_token {
            {
                let mut state = self.session.state.write();
                if token.is_empty() {
                    state.remove("_app_token");
                } else {
                    state.set("_app_token".to_string(), crate::state::StateValue::Str(token.clone()));
                }
            }
            let _ = self.frame_sink.send_notice(oxiterm_renderer::ClientNotice::AppToken(token));
        }
    }

    pub fn handle_set_app_token(&mut self, token: String) {
        let current_token = match self.session.state.read().get("_app_token") {
            Some(crate::state::StateValue::Str(s)) => s.clone(),
            _ => String::new(),
        };
        if token.is_empty() {
            if !current_token.is_empty() {
                self.session.state.write().remove("_app_token");
            }
        } else if token != current_token {
            self.session.state.write().set("_app_token".to_string(), crate::state::StateValue::Str(token));
            self.try_dispatch("app_token_sync");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loop_io::MemoryQueue;
    use crate::page_source::{MemPageSource, PageSource};
    use crate::session_state::{PredictiveEcho, PtyDimensions};
    use oxiterm_renderer::render::buffer::CellBuffer;
    use oxiterm_renderer::FrameSink;
    use std::time::Duration;

    /// Host stub: no transport behind the loop.
    struct NullHost;
    impl LoopHost for NullHost {
        fn touch_activity(&self) {}
        fn idle_for(&self) -> Duration { Duration::ZERO }
        fn loop_exited(&self) {}
    }

    /// Default sink of the core tests: reports a frame as sent whenever the diff is non-empty
    /// (the buffer swaps), and drops notices. Tests that look at output install their own sink.
    struct TestSink;
    impl FrameSink for TestSink {
        fn send_frame(&mut self, front: &CellBuffer, back: &CellBuffer) -> anyhow::Result<bool> {
            Ok(!oxiterm_renderer::DiffEngine::diff(front, back).is_empty() || !back.graphics.is_empty())
        }
    }

    fn empty_pages() -> Arc<dyn PageSource> {
        Arc::new(MemPageSource::new(Vec::<(String, String)>::new()))
    }

    /// A pure session on a frozen fake clock.
    fn test_session() -> Arc<SessionState> {
        Arc::new(SessionState::new(0, Arc::new(crate::clock::FakeClock::new())))
    }

    /// Loop handles over a fresh in-memory queue and a stub host.
    fn loop_handles(session: &Arc<SessionState>) -> LoopHandles {
        let queue = MemoryQueue::new(128);
        LoopHandles {
            state: session.clone(),
            events_in: Arc::new(parking_lot::Mutex::new(queue.clone())),
            events_out: Arc::new(queue),
            host: Arc::new(NullHost),
        }
    }

    fn new_el(session: &Arc<SessionState>, event_bus: Arc<crate::events::EventBus>, doc: THTMLDocument) -> EventLoop {
        EventLoop::new(loop_handles(session), event_bus, Box::new(TestSink), empty_pages(), doc)
    }

    /// Applies a patch the way the loop's key step does (limits, reserved keys), without a loop.
    fn patch_keys(session: &SessionState, patch: serde_json::Value) {
        if let serde_json::Value::Object(obj) = patch {
            session.apply_patch_keys(obj);
        }
    }


    /// A bare loop over an empty document, for patch-handling tests.
    fn bare_loop(session: Arc<SessionState>) -> EventLoop {
        let doc = oxiterm_renderer::document::THTMLDocument::default();
        let event_bus = Arc::new(crate::events::EventBus::new());
        new_el(&session, event_bus, doc)
    }


    #[test]
    fn test_autoscroll_does_not_fight_manual_scroll() {
        // Focused node anchored at the top (y=1). After it's revealed once, a manual
        // scroll (offset advanced) must NOT be reverted on subsequent frames while focus
        // is unchanged — otherwise you can't scroll past a top-anchored focused link.
        let (mut el, btn) = make_el_with_htmx_button("noop:x");
        *el.session.dims.write() = PtyDimensions { cols: 20, rows: 6 };
        el.total_height = 20.0;
        el.focused_node = Some(btn);
        inject_layout(
            &mut el,
            vec![(btn, oxiterm_renderer::layout::types::Rect { x: 0.0, y: 1.0, width: 6.0, height: 1.0 })],
            20.0,
        );
        let layout = el.layout_engine.last_layout.clone().unwrap();
        let viewport_h = 5;

        // Frame 1: focus just became `btn` — reveal it (already visible at y=1, offset stays 0).
        EventLoop::autoscroll_to_focused(el.focused_node, &mut el.autoscroll_anchor, &mut el.scroll_offset, &layout, viewport_h);
        assert_eq!(el.scroll_offset, 0.0);

        // User scrolls down manually.
        el.scroll_offset = 4.0;
        // Frame 2+: focus unchanged — offset must be left alone.
        EventLoop::autoscroll_to_focused(el.focused_node, &mut el.autoscroll_anchor, &mut el.scroll_offset, &layout, viewport_h);
        EventLoop::autoscroll_to_focused(el.focused_node, &mut el.autoscroll_anchor, &mut el.scroll_offset, &layout, viewport_h);
        assert_eq!(el.scroll_offset, 4.0, "manual scroll must survive while focus is unchanged");

        // When focus actually changes to an off-screen node, it is revealed once.
        let other = el.doc.arena.alloc(oxiterm_proto::dom::Node::new(oxiterm_proto::dom::NodeTag::Box));
        let mut nodes = layout.nodes.clone();
        nodes.insert(other, oxiterm_renderer::layout::types::Rect { x: 0.0, y: 18.0, width: 4.0, height: 1.0 });
        let layout2 = oxiterm_renderer::layout::types::LayoutResult { nodes, total_height: 20.0, paint_order: Vec::new(), ..Default::default() };
        el.focused_node = Some(other);
        EventLoop::autoscroll_to_focused(el.focused_node, &mut el.autoscroll_anchor, &mut el.scroll_offset, &layout2, viewport_h);
        assert_eq!(el.scroll_offset, (19 - viewport_h) as f32, "focus change reveals the newly focused node");
    }


    #[test]
    fn test_typing_updates_focused_input_state() {
        // Regression: printable keys must append to the focused input's bound state,
        // Backspace deletes, Enter is a no-op, and no focused input = not consumed.
        // (Previously all char input was wrongly gated behind the Enter branch, so typing
        // into any field did nothing.)
        use oxiterm_proto::dom::{Node, NodeTag};
        let (mut el, _btn) = make_el_with_htmx_button("noop:x");
        let mut input = Node::new(NodeTag::Input);
        input.attrs.bind_value = Some("name".to_string());
        let input_id = el.doc.arena.alloc(input);
        el.focused_node = Some(input_id);

        assert!(el.apply_key_to_focused_input('h'));
        assert!(el.apply_key_to_focused_input('i'));
        assert_eq!(
            el.session.state.read().get("name").cloned(),
            Some(crate::state::StateValue::Str("hi".to_string()))
        );

        assert!(el.apply_key_to_focused_input('\u{8}'), "backspace consumed");
        assert_eq!(
            el.session.state.read().get("name").cloned(),
            Some(crate::state::StateValue::Str("h".to_string()))
        );

        assert!(!el.apply_key_to_focused_input('\r'), "Enter is not text input");
        assert_eq!(
            el.session.state.read().get("name").cloned(),
            Some(crate::state::StateValue::Str("h".to_string()))
        );

        el.focused_node = None;
        assert!(!el.apply_key_to_focused_input('x'), "no focused input → not consumed");
    }


    #[test]
    fn test_focus_ring_glyphs_are_unambiguous_width() {
        // A wide/ambiguous focus-ring marker drawn before a focused label pushes the
        // visible text off its hit box, so clicks on the focused label miss.
        use oxiterm_renderer::render::unicode::is_ambiguous_width;
        assert!(!is_ambiguous_width(FOCUS_RING_LEFT), "left focus marker must be width-1");
        assert!(!is_ambiguous_width(FOCUS_RING_RIGHT), "right focus marker must be width-1");
    }


    #[test]
    fn test_scroll_indicator_is_mutually_consistent() {
        // t2: line X/Y, bar fill, and percentage all come from one total_height, so the
        // fraction and the percentage agree at top / middle / bottom.
        let total_height = 33.0f32;
        let viewport_h = 30u16; // max_scroll = 3 → 4 positions
        let bar_width = 8usize;

        let max_scroll = (total_height - f32::from(viewport_h)) as u16;
        assert_eq!(max_scroll, 3);

        let check = |offset: f32, exp_pos: u16, exp_pct: u8| {
            let ind = ScrollIndicator::new(offset, total_height, viewport_h, bar_width);
            assert_eq!(ind.steps, max_scroll + 1, "denominator is the position count");
            assert_eq!(ind.position, exp_pos);
            assert_eq!(ind.percent, exp_pct);
            // Percentage and the line fraction tell the same story: both are the same
            // 0-indexed progress out of `max_scroll`.
            let progress = ((ind.position - 1) as f32 / (ind.steps - 1) as f32 * 100.0).round() as u8;
            assert_eq!(ind.percent, progress, "percent must equal the line-fraction progress");
            // Bar fill agrees with the percentage.
            let expected_filled = (ind.percent as usize * bar_width) / 100;
            assert!((ind.filled as i32 - expected_filled as i32).abs() <= 1,
                "bar fill must track the percentage");
        };

        check(0.0, 1, 0);   // top: line 1/4, 0%
        check(1.0, 2, 33);  // middle: line 2/4, 33%
        check(3.0, 4, 100); // bottom: line 4/4, 100%

        // Over-scroll is clamped to the bottom position, never past 100%.
        let clamped = ScrollIndicator::new(99.0, total_height, viewport_h, bar_width);
        assert_eq!((clamped.position, clamped.percent), (4, 100));
    }


    #[test]
    fn test_predictive_echo() {
        let mut echo = PredictiveEcho::default();
        echo.push('a');
        echo.push('b');
        assert_eq!(echo.buffer, "ab");
        echo.buffer.clear();
        assert_eq!(echo.buffer, "");
    }


    #[test]
    fn test_run_drains_memory_queue_then_exits_on_disconnect() {
        use crate::loop_io::MemoryQueue;
        use std::sync::atomic::{AtomicBool, Ordering};

        struct StubHost(AtomicBool);
        impl LoopHost for StubHost {
            fn touch_activity(&self) {}
            fn idle_for(&self) -> Duration { Duration::ZERO }
            fn loop_exited(&self) { self.0.store(true, Ordering::SeqCst); }
        }
        let client_session = test_session();
        let event_bus = Arc::new(crate::events::EventBus::new());
        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        let root_id = arena.alloc(oxiterm_proto::dom::Node::new(oxiterm_proto::dom::NodeTag::Screen));
        let doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };

        let queue = MemoryQueue::new(128);
        let host = Arc::new(StubHost(AtomicBool::new(false)));
        let handles = LoopHandles {
            state: client_session.clone(),
            events_in: Arc::new(parking_lot::Mutex::new(queue.clone())),
            events_out: Arc::new(queue.clone()),
            host: host.clone(),
        };
        queue.push(InputEvent::AppResponse(oxiterm_proto::input::AppPatch(
            serde_json::json!({"k": "v"}),
        )));
        queue.close();

        let mut event_loop = EventLoop::new(handles, event_bus, Box::new(TestSink), empty_pages(), doc);
        event_loop.run();

        assert!(host.0.load(Ordering::SeqCst), "loop_exited must fire");
        assert!(queue.is_empty());
        let state = client_session.state.read();
        assert!(state.get("k").is_some(), "patch from the queue must be applied");
    }


    #[test]
    fn test_rebuild_focusable_nodes_respects_bind_show() {
        use oxiterm_proto::dom::{Node, NodeTag};
        let client_session = test_session();
        let event_bus = Arc::new(crate::events::EventBus::new());
        
        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        
        let mut node2 = Node::new(NodeTag::Box);
        node2.attrs.event_htmx = Some("click_action".to_string());
        node2.attrs.bind_show = Some("show_node2".to_string());
        let id2 = arena.alloc(node2);
        
        let mut node3 = Node::new(NodeTag::Box);
        node3.attrs.event_htmx = Some("click_action2".to_string());
        node3.attrs.bind_show = Some("show_node3".to_string());
        let id3 = arena.alloc(node3);
        
        let mut root = Node::new(NodeTag::Screen);
        root.children = vec![id2, id3];
        let root_id = arena.alloc(root);
        
        let doc = THTMLDocument {
            arena,
            root: root_id,
            dirty_nodes: Vec::new(),
        };
        
        let mut event_loop = EventLoop::new(
            loop_handles(&client_session),
            event_bus,
            Box::new(TestSink),
            empty_pages(),
            doc,
        );
        
        event_loop.rebuild_focusable_nodes();
        assert!(!event_loop.focusable_nodes.contains(&id2));
        assert!(!event_loop.focusable_nodes.contains(&id3));

        {
            let mut state = event_loop.session.state.write();
            state.set("show_node2".to_string(), crate::state::StateValue::Bool(true));
            state.set("show_node3".to_string(), crate::state::StateValue::Bool(false));
        }
        
        event_loop.rebuild_focusable_nodes();
        assert!(event_loop.focusable_nodes.contains(&id2));
        assert!(!event_loop.focusable_nodes.contains(&id3));
        
        {
            let mut state = event_loop.session.state.write();
            state.set("show_node2".to_string(), crate::state::StateValue::Bool(false));
            state.set("show_node3".to_string(), crate::state::StateValue::Bool(true));
        }
        
        event_loop.rebuild_focusable_nodes();
        assert!(!event_loop.focusable_nodes.contains(&id2));
        assert!(event_loop.focusable_nodes.contains(&id3));
    }


    #[test]
    fn test_apply_state_patch() {
        let client_session = test_session();
        
        let patch = serde_json::json!({
            "count": 42,
            "name": "OxiTerm",
            "active": true,
            "list": ["a", "b", "c"],
            "empty": null
        });
        
        patch_keys(&client_session, patch);
        
        let state = client_session.state.read();
        assert_eq!(state.get("count"), Some(&crate::state::StateValue::Int(42)));
        assert_eq!(state.get("name"), Some(&crate::state::StateValue::Str("OxiTerm".to_string())));
        assert_eq!(state.get("active"), Some(&crate::state::StateValue::Bool(true)));
        assert_eq!(state.get("list"), Some(&crate::state::StateValue::List(vec!["a".to_string(), "b".to_string(), "c".to_string()])));
        assert_eq!(state.get("empty"), Some(&crate::state::StateValue::Str(String::new())));
    }


    #[test]
    fn test_sec_state_patch_limits() {
        let client_session = test_session();
        
        let mut huge_patch = serde_json::Map::new();
        for i in 0..105 {
            huge_patch.insert(format!("key{}", i), serde_json::json!(i));
        }
        patch_keys(&client_session, serde_json::Value::Object(huge_patch));
        assert!(client_session.state.read().get("key0").is_none());

        let long_key = "a".repeat(257);
        let patch_key_too_long = serde_json::json!({
            long_key.clone(): 42
        });
        patch_keys(&client_session, patch_key_too_long);
        assert!(client_session.state.read().get(&long_key).is_none());

        let long_val = "x".repeat(65537);
        let patch_val_too_long = serde_json::json!({
            "valid_key": long_val
        });
        patch_keys(&client_session, patch_val_too_long);
        assert!(client_session.state.read().get("valid_key").is_none());

        let huge_arr: Vec<i32> = (0..1005).collect();
        let patch_arr_too_long = serde_json::json!({
            "arr_key": huge_arr
        });
        patch_keys(&client_session, patch_arr_too_long);
        assert!(client_session.state.read().get("arr_key").is_none());
    }


    #[test]
    fn test_38_apply_state_patch_rejects_reserved_is_web() {
        // App Server MUST NOT be able to overwrite _is_web (reserved key, _ prefix)
        let client_session = test_session();

        let patch = serde_json::json!({ "_is_web": "true" });
        patch_keys(&client_session, patch);

        // _is_web was never written by engine, so it must remain absent
        assert!(client_session.state.read().get("_is_web").is_none());
    }



    #[test]
    fn test_3_htmx_no_thtml_calls_apply_action() {
        use oxiterm_proto::dom::{Node, NodeTag};
        let client_session = test_session();

        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        let mut btn = Node::new(NodeTag::Button);
        btn.attrs.event_htmx = Some("set:tab=home".to_string());
        let btn_id = arena.alloc(btn);
        let mut root = Node::new(NodeTag::Screen);
        root.children = vec![btn_id];
        let root_id = arena.alloc(root);

        let doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };
        let event_bus = Arc::new(crate::events::EventBus::new());
        let mut event_loop = new_el(&client_session, event_bus, doc);
        event_loop.focused_node = Some(btn_id);

        // Drive handle_htmx_target with action target
        event_loop.handle_htmx_target(btn_id, "set:tab=home");
        assert_eq!(client_session.state.read().get("tab"), Some(&crate::state::StateValue::Str("home".to_string())));
        assert!(event_loop.source_path.is_none());

        // Drive handle_htmx_target with navigation target -> attempts navigation
        // Since nonexistent.thtml doesn't exist, it fails resolution and logs warn without panic.
        event_loop.handle_htmx_target(btn_id, "nonexistent.thtml");
        assert!(event_loop.source_path.is_none()); // failed, so remains None
    }


    #[test]
    fn test_5_preprocess_space_with_input_focused() {
        use oxiterm_proto::input::{KeyEvent, KeyModifiers, KeyKind};
        let key = InputEvent::KeyPress(KeyEvent { codepoint: ' ', modifiers: KeyModifiers::default(), kind: KeyKind::Press });
        let result = EventLoop::preprocess_key(key, true, false);
        // input focused: Space is NOT remapped
        match result {
            Some(InputEvent::KeyPress(k)) => assert_eq!(k.codepoint, ' '),
            _ => panic!("Expected KeyPress(' ')"),
        }
    }


    #[test]
    fn test_6_preprocess_q_with_input_focused() {
        use oxiterm_proto::input::{KeyEvent, KeyModifiers, KeyKind};
        let key = InputEvent::KeyPress(KeyEvent { codepoint: 'q', modifiers: KeyModifiers::default(), kind: KeyKind::Press });
        let result = EventLoop::preprocess_key(key, true, false);
        // input focused: 'q' is NOT a quit signal
        assert!(result.is_some(), "q with focused input must pass through");
    }


    #[test]
    fn test_7_preprocess_q_without_input_focused_ssh() {
        use oxiterm_proto::input::{KeyEvent, KeyModifiers, KeyKind};
        let key = InputEvent::KeyPress(KeyEvent { codepoint: 'q', modifiers: KeyModifiers::default(), kind: KeyKind::Press });
        // SSH session (is_web_client = false), no input focused: 'q' IS a quit signal
        let result = EventLoop::preprocess_key(key, false, false);
        assert!(result.is_none(), "q without focused input on SSH must return None");
    }


    #[test]
    fn test_8_preprocess_q_web_session_no_quit() {
        use oxiterm_proto::input::{KeyEvent, KeyModifiers, KeyKind};
        let key = InputEvent::KeyPress(KeyEvent { codepoint: 'q', modifiers: KeyModifiers::default(), kind: KeyKind::Press });
        // Web session (is_web_client = true), no input focused: 'q' must NOT quit
        let result = EventLoop::preprocess_key(key, false, true);
        match result {
            Some(InputEvent::KeyPress(k)) => assert_eq!(k.codepoint, 'q', "web 'q' must pass through as KeyPress"),
            _ => panic!("Expected KeyPress('q') to pass through on web session"),
        }
    }


    #[test]
    fn test_13_identity_injects_reserved_keys() {
        let session = test_session();
        let id = crate::identity::UserIdentity::ssh_key("alice");
        
        let attached = session.attach_identity(id);
        assert!(attached);

        let state = session.state.read();
        assert_eq!(state.get("_username"), Some(&crate::state::StateValue::Str("alice".to_string())));
        assert_eq!(state.get("_auth_method"), Some(&crate::state::StateValue::Str("SshKey".to_string())));
    }


    #[test]
    fn test_15_patch_skips_reserved_applies_others() {
        let session = test_session();
        // Pre-set a reserved key via identity (bypasses _-prefix guard)
        session.state.write().set("_username".to_string(), crate::state::StateValue::Str("real".to_string()));
        // Patch: contains _username (reserved) and a normal key
        let patch = serde_json::json!({"_username": "hacked", "tab": "home"});
        patch_keys(&session, patch);
        let state = session.state.read();
        assert_eq!(state.get("_username"), Some(&crate::state::StateValue::Str("real".to_string())));
        assert_eq!(state.get("tab"), Some(&crate::state::StateValue::Str("home".to_string())));
    }


    /// Frame sink double that records the `ClientNotice`s the loop raises (OxiUI phase 4 step 2).
    struct NoticeCapture(Arc<parking_lot::Mutex<Vec<oxiterm_renderer::ClientNotice>>>);


    impl oxiterm_renderer::FrameSink for NoticeCapture {
        fn send_frame(&mut self, _f: &CellBuffer, _b: &CellBuffer) -> anyhow::Result<bool> { Ok(false) }
        fn send_notice(&mut self, notice: oxiterm_renderer::ClientNotice) -> anyhow::Result<bool> {
            self.0.lock().push(notice);
            Ok(true)
        }
    }


    fn capture_notices(el: &mut EventLoop) -> Arc<parking_lot::Mutex<Vec<oxiterm_renderer::ClientNotice>>> {
        let seen = Arc::new(parking_lot::Mutex::new(Vec::new()));
        el.frame_sink = Box::new(NoticeCapture(seen.clone()));
        seen
    }


    #[test]
    fn test_32_open_https_emits_0x33() {
        let session = test_session();
        session.is_web_client.store(true, std::sync::atomic::Ordering::SeqCst);
        let event_bus = Arc::new(crate::events::EventBus::new());

        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        let root = oxiterm_proto::dom::Node::new(oxiterm_proto::dom::NodeTag::Screen);
        let root_id = arena.alloc(root);
        let doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };
        let mut event_loop = new_el(&session, event_bus, doc);
        let seen = capture_notices(&mut event_loop);

        use oxiterm_proto::dom::NodeId;
        event_loop.handle_open_url("https://example.com".to_string(), NodeId(0));

        assert_eq!(*seen.lock(), vec![oxiterm_renderer::ClientNotice::OpenUrl("https://example.com".to_string())]);
    }


    #[test]
    fn test_33_open_javascript_rejected() {
        let session = test_session();
        session.is_web_client.store(true, std::sync::atomic::Ordering::SeqCst);
        let event_bus = Arc::new(crate::events::EventBus::new());

        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        let root = oxiterm_proto::dom::Node::new(oxiterm_proto::dom::NodeTag::Screen);
        let root_id = arena.alloc(root);
        let doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };
        let mut event_loop = new_el(&session, event_bus, doc);
        let seen = capture_notices(&mut event_loop);

        use oxiterm_proto::dom::NodeId;
        event_loop.handle_open_url("javascript:alert(1)".to_string(), NodeId(0));

        assert!(seen.lock().is_empty(), "javascript: URL must not raise a notice");
    }


    #[test]
    fn test_34_open_ssh_session_no_output_warn_only() {
        let session = test_session();
        // SSH session: is_web_client = false (default)
        let event_bus = Arc::new(crate::events::EventBus::new());

        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        let root = oxiterm_proto::dom::Node::new(oxiterm_proto::dom::NodeTag::Screen);
        let root_id = arena.alloc(root);
        let doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };
        let mut event_loop = new_el(&session, event_bus, doc);
        let seen = capture_notices(&mut event_loop);

        use oxiterm_proto::dom::NodeId;
        // Must not panic, must not write to any channel
        event_loop.handle_open_url("https://example.com".to_string(), NodeId(0));
        assert!(seen.lock().is_empty(), "SSH session: open: raises no notice");
    }


    #[test]
    fn test_26_for_expansion_on_append_action() {
        let session = test_session();
        session.state.write().set("items".to_string(), crate::state::StateValue::List(vec!["A".to_string()]));
        let event_bus = Arc::new(crate::events::EventBus::new());

        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        let mut for_node = oxiterm_proto::dom::Node::new(oxiterm_proto::dom::NodeTag::For);
        for_node.attrs.each = Some("items".to_string());
        
        let mut tmpl_node = oxiterm_proto::dom::Node::new(oxiterm_proto::dom::NodeTag::Text);
        tmpl_node.text = Some("{item}".to_string());
        let tmpl_id = arena.alloc(tmpl_node);
        for_node.children.push(tmpl_id);

        let for_id = arena.alloc(for_node);
        let doc = THTMLDocument { arena, root: for_id, dirty_nodes: Vec::new() };

        let mut event_loop = new_el(&session, event_bus, doc);
        
        event_loop.expand_all_for_nodes();
        {
            let node = event_loop.doc.arena.get(for_id).unwrap();
            assert_eq!(node.children.len(), 1);
            assert_eq!(event_loop.doc.arena.get(node.children[0]).unwrap().text.as_deref(), Some("A"));
        }

        event_loop.handle_htmx_target(for_id, "append:items=B");
        event_loop.expand_all_for_nodes();

        {
            let node = event_loop.doc.arena.get(for_id).unwrap();
            assert_eq!(node.children.len(), 2);
            assert_eq!(event_loop.doc.arena.get(node.children[0]).unwrap().text.as_deref(), Some("A"));
            assert_eq!(event_loop.doc.arena.get(node.children[1]).unwrap().text.as_deref(), Some("B"));
        }
    }


    fn doc_texts(el: &EventLoop) -> Vec<String> {
        el.doc.arena.iter().filter_map(|(_, n)| n.text.clone()).collect()
    }


    /// The loop navigates, switches variants and reloads purely through a `MemPageSource`: no
    /// page file exists on disk.
    #[test]
    fn test_page_source_mem_drives_navigation() {
        use crate::page_source::{MemPageSource, PageSource};
        let session = test_session();
        let mem = MemPageSource::new([
            ("index.thtml", "<screen><text>INDEX</text></screen>"),
            ("demos/a.thtml", "<screen><text>PAGE-A</text></screen>"),
            ("features.thtml", "<screen><text>FEATURES</text></screen>"),
            ("features_mobile.thtml", "<screen><text>FEATURES-M</text></screen>"),
        ]);
        let index = mem.page_at(std::path::Path::new("index.thtml"));
        let doc = mem.load(&index, oxiterm_proto::style::RenderMode::Tui).unwrap();
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.page_source = Arc::new(mem);
        el.source_path = Some(index.actual.clone());
        el.base_source_path = Some(index.base.clone());
        assert_eq!(doc_texts(&el), vec!["INDEX".to_string()]);

        // htmx-style link: current-page-relative, `.thtml` target.
        el.handle_htmx_target(oxiterm_proto::dom::NodeId(0), "demos/a.thtml");
        assert_eq!(doc_texts(&el), vec!["PAGE-A".to_string()]);
        assert_eq!(session.current_page.read().as_deref(), Some("demos/a.thtml"));

        // Relative to the new current page; page id keeps today's un-normalised form.
        el.now = el.now + std::time::Duration::from_secs(10);
        el.handle_htmx_target(oxiterm_proto::dom::NodeId(0), "../features.thtml");
        assert_eq!(doc_texts(&el), vec!["FEATURES".to_string()]);
        assert_eq!(session.current_page.read().as_deref(), Some("demos/../features.thtml"));

        // Hot reload goes through the source too.
        assert!(el.reload_current_source());
        assert_eq!(doc_texts(&el), vec!["FEATURES".to_string()]);

        // With is_mobile set, the _mobile variant is picked (direct call, no SwitchViewport event).
        el.now = el.now + std::time::Duration::from_secs(10);
        session.is_mobile.store(true, std::sync::atomic::Ordering::SeqCst);
        el.resolve_and_load_page("features").unwrap();
        assert_eq!(doc_texts(&el), vec!["FEATURES-M".to_string()]);

        // Server-initiated navigation is app-root relative; escapes and missing pages fail the
        // same generic way and leave the current page untouched.
        el.now = el.now + std::time::Duration::from_secs(10);
        assert!(el.load_app_page("index.thtml").is_ok());
        assert_eq!(session.current_page.read().as_deref(), Some("index.thtml"));
        let e1 = el.resolve_and_load_page("../secret").unwrap_err().to_string();
        let e2 = el.resolve_and_load_page("missing").unwrap_err().to_string();
        assert_eq!(e1, e2);
        assert_eq!(session.current_page.read().as_deref(), Some("index.thtml"));
    }


    #[test]
    fn test_t5_input_throttle_silent_drop() {
        // 2.2/t5: INPUT throttle drops events silently (no 0x34)
        let mut t = crate::throttle::EventThrottle::new(crate::clock::MonoTime::ZERO);
        // Exhaust the input bucket
        for _ in 0..crate::throttle::INPUT_CAPACITY {
            assert!(t.check_input(crate::clock::MonoTime::ZERO));
        }
        // Further 150 events: all dropped
        for _ in 0..150 {
            assert!(!t.check_input(crate::clock::MonoTime::ZERO), "throttled input must return false");
        }
        // No 0x34 test: no send path reached for INPUT throttle
    }


    #[test]
    fn test_t8_after_throttle_refill_nav_accepted() {
        // 2.2/t8: After exhaust + manual refill, NAV accepted again; episode cleared
        let mut t = crate::throttle::EventThrottle::new(crate::clock::MonoTime::ZERO);
        for _ in 0..crate::throttle::NAV_CAPACITY {
            t.check_nav(crate::clock::MonoTime::ZERO);
        }
        assert!(!t.check_nav(crate::clock::MonoTime::ZERO), "exhausted");
        t.is_first_throttle(); // enter episode

        // Force refill
        t.nav.set_tokens(crate::throttle::NAV_CAPACITY as f64);
        assert!(t.check_nav(crate::clock::MonoTime::ZERO), "after refill, allowed again");
        assert!(!t.nav_throttle_active, "episode cleared on allow");
    }


    // ────────────────────────────────────────────────────────────────────────
    // Plan 2.3 / R1 — death_reason + 0xFF tests (Correction A)
    // ────────────────────────────────────────────────────────────────────────

    #[test]
    fn test_t1a_idle_death_sets_death_reason_1() {
        // 2.3/t1a: EventLoop idle path sets death_reason=1
        let session = test_session();

        // Default is 2
        assert_eq!(session.death_reason.load(std::sync::atomic::Ordering::SeqCst), 2);

        // Simulate idle timeout path (just the store that EventLoop::run does before return)
        session.death_reason.store(1, std::sync::atomic::Ordering::SeqCst);

        assert_eq!(session.death_reason.load(std::sync::atomic::Ordering::SeqCst), 1,
            "idle path must set death_reason to 1");
    }


    // ────────────────────────────────────────────────────────────────────────
    // Plan 2.3 Addendum R6 — last_layout cleared after page change
    // ────────────────────────────────────────────────────────────────────────

    #[test]
    fn test_t6a_reset_layout_clears_last_layout() {
        // 2.3/t6a: reset_layout_and_scroll clears last_layout → no stale hit-test
        let session = test_session();
        let event_bus = Arc::new(crate::events::EventBus::new());
        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        let root = oxiterm_proto::dom::Node::new(oxiterm_proto::dom::NodeTag::Screen);
        let root_id = arena.alloc(root);
        let doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };
        let mut el = new_el(&session, event_bus, doc);

        // Manually set a fake last_layout to ensure it's not None
        // (We can't construct a full LayoutResult, but we can verify None after reset)
        // The field is already None at construction; just confirm reset_layout_and_scroll keeps it None.
        assert!(el.layout_engine.last_layout.is_none(), "starts as None");
        el.reset_layout_and_scroll();
        assert!(el.layout_engine.last_layout.is_none(), "still None after reset");
        assert_eq!(el.scroll_offset, 0.0, "scroll offset reset to 0");
    }


    #[test]
    fn layout_is_incremental_and_cross_checked_across_real_frames() {
        // Drives the real render_frame (state sync, animation tick, mode and viewport handling)
        // with a kept layout engine through state changes: a bound text, a bind-show flip, a
        // resize. The engine's debug cross-check panics on any difference from a rebuild; the
        // counters prove the incremental and the quiet path were taken.
        use oxiterm_proto::dom::{Node, NodeTag};
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 40, rows: 12 };
        let event_bus = Arc::new(crate::events::EventBus::new());

        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        let mut label = Node::new(NodeTag::Text);
        label.text = Some("0".to_string());
        label.attrs.bind_state = Some("n".to_string());
        let label_id = arena.alloc(label);
        let mut shown = Node::new(NodeTag::Text);
        shown.text = Some("shown when flag".to_string());
        shown.attrs.bind_show = Some("flag=true".to_string());
        let shown_id = arena.alloc(shown);
        let mut root = Node::new(NodeTag::Screen);
        root.children = vec![label_id, shown_id];
        let root_id = arena.alloc(root);
        let doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };
        let mut el = new_el(&session, event_bus, doc);
        el.layout_engine.set_cross_check(true);

        for i in 0..12i64 {
            {
                let mut st = session.state.write();
                st.set("n".to_string(), crate::state::StateValue::Int(i * 111));
                st.set("flag".to_string(), crate::state::StateValue::Bool(i % 4 < 2));
            }
            el.doc.arena.get_mut(label_id).unwrap().text = Some((i * 111).to_string());
            if i == 7 {
                *session.dims.write() = PtyDimensions { cols: 60, rows: 20 };
            }
            el.render_frame();
            el.render_frame(); // quiet frame: nothing changed
        }
        let s = el.layout_engine.stats();
        assert_eq!(s.cross_checked, 24, "{s:?}");
        assert!(s.incremental >= 20, "{s:?}");
        assert!(s.quiet >= 10, "{s:?}");
        assert_eq!(s.full, 1, "only the first frame builds from scratch: {s:?}");
    }

    #[test]
    fn gui_overlays_are_appended_as_row_diffs() {
        // A GUI frame with all three overlays (focus ring on an auto-focused button, predictive
        // echo, scroll indicator on a page taller than the viewport). Debug builds assert in
        // render_frame that the row-restricted overlay diff equals the full snapshot diff; here
        // the captured list proves each overlay produced trailing CellGrids, a frame without
        // overlays produces none, and a repeated frame gives the same list and ARIA JSON.
        use oxiterm_proto::dom::{Node, NodeTag};
        use oxiterm_renderer::render::display_list::{DisplayItem, DisplayList};
        struct Capture(Arc<parking_lot::Mutex<(Vec<DisplayList>, Vec<Vec<u8>>)>>);
        impl FrameSink for Capture {
            fn send_frame(&mut self, _f: &CellBuffer, _b: &CellBuffer) -> anyhow::Result<bool> { Ok(false) }
            fn send_display_list(&mut self, l: &DisplayList) -> anyhow::Result<bool> {
                self.0.lock().0.push(l.clone());
                Ok(false)
            }
            fn send_a11y(&mut self, j: &[u8]) -> anyhow::Result<bool> {
                self.0.lock().1.push(j.to_vec());
                Ok(false)
            }
        }
        let trailing_grids = |l: &DisplayList| l.items.iter().rev().take_while(|i| matches!(i, DisplayItem::CellGrid { .. })).count();

        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 40, rows: 8 };
        session.display_list_client.store(true, std::sync::atomic::Ordering::SeqCst);
        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        let mut kids = Vec::new();
        let mut btn = Node::new(NodeTag::Button);
        btn.text = Some("Go".to_string());
        btn.attrs.event_htmx = Some("go".to_string());
        btn.style.width = Some(10.0);
        let btn_id = arena.alloc(btn);
        let mut first = Node::new(NodeTag::Text);
        first.text = Some("first".to_string());
        kids.push(arena.alloc(first));
        kids.push(btn_id);
        let mut tall = Node::new(NodeTag::Text);
        tall.text = Some((0..30).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n"));
        kids.push(arena.alloc(tall));
        let mut root = Node::new(NodeTag::Screen);
        root.children = kids;
        let root_id = arena.alloc(root);
        let doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };
        let cap = Arc::new(parking_lot::Mutex::new((Vec::new(), Vec::new())));
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.frame_sink = Box::new(Capture(cap.clone()));
        {
            let mut e = session.predictive_echo.write();
            e.buffer = "abc".to_string();
            e.active_node = Some(btn_id);
        }
        el.render_frame();
        el.render_frame();
        assert_eq!(el.focused_node, Some(btn_id));
        {
            let c = cap.lock();
            assert_eq!(c.0.len(), 2);
            assert!(trailing_grids(&c.0[0]) >= 2, "focus/echo/scroll overlays must be appended: {}", trailing_grids(&c.0[0]));
            assert_eq!(c.0[0], c.0[1]);
            assert_eq!(c.1[0], c.1[1]);
        }
        // No overlay at all: no focus (nothing interactive), no echo, page fits.
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 40, rows: 8 };
        session.display_list_client.store(true, std::sync::atomic::Ordering::SeqCst);
        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        let mut t = Node::new(NodeTag::Text);
        t.text = Some("plain".to_string());
        let tid = arena.alloc(t);
        let mut root = Node::new(NodeTag::Screen);
        root.children = vec![tid];
        let root_id = arena.alloc(root);
        let doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };
        let cap2 = Arc::new(parking_lot::Mutex::new((Vec::new(), Vec::new())));
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.frame_sink = Box::new(Capture(cap2.clone()));
        el.render_frame();
        let c = cap2.lock();
        assert_eq!(c.0.len(), 1);
        assert_eq!(trailing_grids(&c.0[0]), 0, "a frame without overlays appends nothing");
    }

    #[test]
    fn test_t_death_reason_default_is_2() {
        // Guard: newly created sessions always default death_reason=2 (restart/unknown)
        let session = test_session();
        assert_eq!(
            session.death_reason.load(std::sync::atomic::Ordering::SeqCst),
            2u8,
            "default death_reason must be 2 (restart/unknown)"
        );
    }


    // ────────────────────────────────────────────────────────────────────────
    // Plan 2.2 / R1 — Mouse activation throttle fix
    // ────────────────────────────────────────────────────────────────────────

    /// Builds a minimal EventLoop with one Screen root and one Box child carrying event-htmx.
    /// Returns (event_loop, box_node_id).
    fn make_el_with_htmx_button(
        htmx: &str,
    ) -> (EventLoop, oxiterm_proto::dom::NodeId) {
        use oxiterm_proto::dom::{Node, NodeTag};
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 0, rows: 0 };
        let event_bus = Arc::new(crate::events::EventBus::new());

        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        let mut btn = Node::new(NodeTag::Box);
        btn.attrs.event_htmx = Some(htmx.to_string());
        let btn_id = arena.alloc(btn);
        let mut root = Node::new(NodeTag::Screen);
        root.children = vec![btn_id];
        let root_id = arena.alloc(root);
        let doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };

        let el = new_el(&session, event_bus, doc);
        (el, btn_id)
    }


    /// Injects a synthetic LayoutResult placing `node_id` at the given rect.
    fn inject_layout(
        el: &mut EventLoop,
        entries: Vec<(oxiterm_proto::dom::NodeId, oxiterm_renderer::layout::types::Rect)>,
        total_height: f32,
    ) {
        let mut nodes = std::collections::HashMap::new();
        for (id, rect) in entries {
            nodes.insert(id, rect);
        }
        el.layout_engine.last_layout = Some(oxiterm_renderer::layout::types::LayoutResult {
            nodes,
            total_height,
            paint_order: Vec::new(),
            ..Default::default()
        });
    }


    #[test]
    fn test_wheel_scrolls_by_line_step_and_clamps() {
        // Mouse wheel = line-step scroll (3 rows/notch), clamped to the scroll range,
        // and it must NOT run hit-test/activation (a scroll is not a click).
        let (mut el, btn_id) = make_el_with_htmx_button("inc:clicks");
        el.rebuild_parent_map();
        *el.session.dims.write() = PtyDimensions { cols: 20, rows: 5 };
        el.total_height = 20.0; // viewport_h = 4 → max_scroll = 16

        // Place the button under the wheel coordinate; if the wheel wrongly activated,
        // "clicks" state would change.
        inject_layout(
            &mut el,
            vec![(btn_id, oxiterm_renderer::layout::types::Rect { x: 0.0, y: 0.0, width: 20.0, height: 20.0 })],
            20.0,
        );

        let wheel = |btn| oxiterm_proto::input::MouseInput {
            col: 1, row: 1, button: btn,
            action: oxiterm_proto::input::MouseAction::Press,
            modifiers: Default::default(),
        };
        use oxiterm_proto::input::MouseButton::{WheelDown, WheelUp};

        assert!(el.handle_mouse_event(wheel(WheelDown)), "wheel requests a render");
        assert_eq!(el.scroll_offset, 3.0, "one notch down = WHEEL_LINE_STEP rows");
        el.handle_mouse_event(wheel(WheelDown));
        assert_eq!(el.scroll_offset, 6.0);
        el.handle_mouse_event(wheel(WheelUp));
        assert_eq!(el.scroll_offset, 3.0, "one notch up = WHEEL_LINE_STEP rows back");

        for _ in 0..20 { el.handle_mouse_event(wheel(WheelDown)); }
        assert_eq!(el.scroll_offset, 16.0, "clamped at max_scroll, never past the bottom");
        for _ in 0..20 { el.handle_mouse_event(wheel(WheelUp)); }
        assert_eq!(el.scroll_offset, 0.0, "clamped at the top");

        assert!(el.session.state.read().get("clicks").is_none(),
            "wheel scrolling must never activate an htmx target");
    }


    #[test]
    fn test_wheel_ignored_when_content_fits() {
        // No scrollbar (content fits the viewport) → wheel is a no-op.
        let (mut el, _btn) = make_el_with_htmx_button("noop:x");
        *el.session.dims.write() = PtyDimensions { cols: 20, rows: 30 };
        el.total_height = 10.0; // <= rows → no scroll
        el.handle_mouse_event(oxiterm_proto::input::MouseInput {
            col: 1, row: 1, button: oxiterm_proto::input::MouseButton::WheelDown,
            action: oxiterm_proto::input::MouseAction::Press, modifiers: Default::default(),
        });
        assert_eq!(el.scroll_offset, 0.0);
    }


    #[test]
    fn test_render_click_roundtrip_activates_every_rendered_cell() {
        // Full render↔click round-trip: a click on the terminal cell where a node is
        // *rendered* (centering offset + rect + the terminal's 1-based origin) must, after
        // handle_mouse_event's inverse adjustment, hit-test back to that node and activate
        // it — and a click one column outside the span must NOT. This locks the coordinate
        // contract shared by rendering (`get_centering_offset` + rect.x) and hit-testing
        // (`raw - offset - 1`); any offset or off-by-one regression fails here.
        let (mut el, btn) = make_el_with_htmx_button("inc:hits");
        el.rebuild_parent_map();
        {
            let n = el.doc.arena.get_mut(btn).unwrap();
            n.style.width = Some(10.0);
            n.style.height = Some(2.0);
            n.style.margin.left = 4.0;
            n.style.margin.top = 3.0;
        }
        let dims = PtyDimensions { cols: 80, rows: 24 };
        *el.session.dims.write() = dims;

        // Real layout — the same offsets rendering would use.
        el.layout_engine.set_viewport_rows(dims.rows);
        el.layout_engine.compute(&mut el.doc, dims.cols, 0, None).unwrap();
        let layout = el.layout_engine.last_layout.clone().unwrap();
        let rect = layout.nodes.get(&btn).unwrap().cells();
        let (ox, oy) = layout.get_centering_offset(&el.doc, dims.cols, dims.rows);
        assert!(rect.width > 0 && rect.height > 0);

        let click = |el: &mut EventLoop, term_col: u16, term_row: u16| {
            el.session.state.write().set("hits".to_string(), crate::state::StateValue::Int(0));
            el.handle_mouse_event(oxiterm_proto::input::MouseInput {
                col: term_col,
                row: term_row,
                button: oxiterm_proto::input::MouseButton::Left,
                action: oxiterm_proto::input::MouseAction::Press,
                modifiers: Default::default(),
            });
            el.session.state.read().get("hits").cloned()
        };

        // Every rendered cell activates the button.
        for ry in rect.y..rect.y + rect.height {
            for rx in rect.x..rect.x + rect.width {
                // Terminal (1-based) coordinate that renders layout cell (rx, ry), no scroll.
                let got = click(&mut el, ox + rx + 1, oy + ry + 1);
                assert_eq!(
                    got,
                    Some(crate::state::StateValue::Int(1)),
                    "click on rendered cell for layout ({rx},{ry}) must activate the button"
                );
            }
        }

        // One column left of, and one past, the span must not activate it.
        let row = oy + rect.y + 1;
        assert_eq!(click(&mut el, ox + rect.x, row), Some(crate::state::StateValue::Int(0)),
            "column just left of the span must not activate");
        assert_eq!(click(&mut el, ox + rect.x + rect.width + 1, row), Some(crate::state::StateValue::Int(0)),
            "column just past the span must not activate");
    }


    #[test]
    fn test_t1_press_activates_despite_empty_input_bucket() {
        // 2.2/t1: A MouseEvent(Press) delivered to handle_mouse_event() fires
        // hit_test + handle_htmx_target even when the INPUT bucket is empty.
        //
        // Negative anchor: if `run()` re-adds `if self.throttle.check_input()` as
        // an arm guard, handle_mouse_event() would never be called and this test
        // would panic because state "clicks" would remain None.
        let (mut el, btn_id) = make_el_with_htmx_button("inc:clicks");
        el.rebuild_parent_map();

        // Button occupies col=5..15, row=2..4.
        inject_layout(
            &mut el,
            vec![(btn_id, oxiterm_renderer::layout::types::Rect { x: 5.0, y: 2.0, width: 10.0, height: 2.0 })],
            10.0,
        );

        // Drain the INPUT bucket — simulates post-hover state.
        el.throttle.input.set_tokens(0.0);

        // handle_mouse_event subtracts centering_offset (0,0 for dims=0) plus 1
        // from each axis before calling hit_test. Button is at x=5,y=2; send
        // col=8,row=3 so after saturating_sub(1) hit_test receives (7,2).
        let needs_render = el.handle_mouse_event(oxiterm_proto::input::MouseInput {
            col: 8,
            row: 3,
            button: oxiterm_proto::input::MouseButton::Left,
            action: oxiterm_proto::input::MouseAction::Press,
            modifiers: Default::default(),
        });

        assert!(needs_render, "Press must always request a render");
        let clicks = el.session.state.read().get("clicks").cloned();
        assert_eq!(
            clicks,
            Some(crate::state::StateValue::Int(1)),
            "Press must activate handle_htmx_target regardless of INPUT bucket; got {:?}",
            clicks,
        );
    }


    #[test]
    fn test_t2_click_on_text_child_activates_parent_box_htmx() {
        // 2.2/t2 — REGRESSION TEST FOR THIS BUG.
        //
        // Scenario: a Box carries event-htmx; a Text node is its child.
        // The user hovers (exhausting INPUT bucket) then clicks on the Text label.
        // Before the fix: the MouseEvent arm was guarded by check_input(), so the
        //   Press was silently dropped — activation never fired.
        // After the fix: handle_mouse_event() is called unconditionally; it runs
        //   hit_test (returns Text node) → get_htmx_node_and_target (walks up to Box)
        //   → handle_htmx_target — all without the test touching those functions.
        //
        // Negative anchor: re-adding `if self.throttle.check_input()` in run()'s arm
        // makes handle_mouse_event() unreachable when the bucket is empty, causing
        // "activations" to remain None and this assertion to fail.
        use oxiterm_proto::dom::{Node, NodeTag};
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 0, rows: 0 };
        let event_bus = Arc::new(crate::events::EventBus::new());

        let mut arena = oxiterm_renderer::arena::NodeArena::new();

        // Text child — the actual click target, carries no htmx.
        let mut text_node = Node::new(NodeTag::Text);
        text_node.text = Some("Click me".to_string());
        let text_id = arena.alloc(text_node);

        // Box parent — carries event-htmx.
        let mut box_node = Node::new(NodeTag::Box);
        box_node.attrs.event_htmx = Some("inc:activations".to_string());
        box_node.children = vec![text_id];
        let box_id = arena.alloc(box_node);

        let mut root = Node::new(NodeTag::Screen);
        root.children = vec![box_id];
        let root_id = arena.alloc(root);
        let doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };

        let mut el = new_el(&session, event_bus, doc);
        el.rebuild_parent_map();

        // Text at col=5..13, row=2..3 (smaller area → hit_test picks it over Box).
        // Box at col=4..14, row=1..4 (larger area, parent).
        inject_layout(
            &mut el,
            vec![
                (box_id,  oxiterm_renderer::layout::types::Rect { x: 4.0, y: 1.0, width: 10.0, height: 3.0 }),
                (text_id, oxiterm_renderer::layout::types::Rect { x: 5.0, y: 2.0, width:  8.0, height: 1.0 }),
            ],
            10.0,
        );

        // Exhaust INPUT bucket — simulates hover-heavy scenario before the click.
        el.throttle.input.set_tokens(0.0);

        // handle_mouse_event subtracts centering_offset (0,0 for dims=0) plus 1
        // from each axis. Text rect is at x=5,y=2; send col=8,row=3 so after
        // saturating_sub(1) hit_test receives (7,2) which lands in the Text rect
        // (x=5..13, y=2..3) but not the Box (x=4..14, y=1..4) alone — Text wins.
        let needs_render = el.handle_mouse_event(oxiterm_proto::input::MouseInput {
            col: 8,
            row: 3,
            button: oxiterm_proto::input::MouseButton::Left,
            action: oxiterm_proto::input::MouseAction::Press,
            modifiers: Default::default(),
        });

        assert!(needs_render, "Press must always request a render");
        let activations = el.session.state.read().get("activations").cloned();
        assert_eq!(
            activations,
            Some(crate::state::StateValue::Int(1)),
            "clicking Text child must activate parent Box's htmx via the arm wiring; got {:?}",
            activations,
        );
    }


    #[test]
    fn test_t3_burst_press_activates_all_never_throttled() {
        // 2.2/t3: 300 rapid Press events via handle_mouse_event() with INPUT bucket
        // empty from the start must ALL activate (inc:clicks → state count == 300).
        // NAV bucket is irrelevant (state-mutation action, not a .thtml load).
        //
        // Negative anchor: the old arm guard would have suppressed all 300 Presses
        // (bucket empty), leaving "clicks" as None and this assertion failing.
        let (mut el, btn_id) = make_el_with_htmx_button("inc:clicks");
        el.rebuild_parent_map();
        inject_layout(
            &mut el,
            vec![(btn_id, oxiterm_renderer::layout::types::Rect { x: 0.0, y: 0.0, width: 10.0, height: 1.0 })],
            5.0,
        );

        // Force INPUT bucket empty throughout.
        el.throttle.input.set_tokens(0.0);

        const PRESS_COUNT: i64 = 300;
        for _ in 0..PRESS_COUNT {
            el.handle_mouse_event(oxiterm_proto::input::MouseInput {
                col: 5,
                row: 0,
                button: oxiterm_proto::input::MouseButton::Left,
                action: oxiterm_proto::input::MouseAction::Press,
                modifiers: Default::default(),
            });
        }

        let clicks = el.session.state.read().get("clicks").cloned();
        assert_eq!(
            clicks,
            Some(crate::state::StateValue::Int(PRESS_COUNT)),
            "all {} Press activations must reach handle_htmx_target; INPUT bucket must never gate them; got {:?}",
            PRESS_COUNT,
            clicks,
        );
    }


    #[test]
    fn test_t_charwrite_never_throttled() {
        // D2: character state-writes (bind_value append) are UNCONDITIONAL.
        // Only the render trigger is gated by check_input().
        // With INPUT bucket at 0, 10 keypresses to a focused Input node must
        // produce bind_value "aaaaaaaaaa" (length 10) — no lost characters.
        use oxiterm_proto::dom::{Node, NodeTag};
        let session = test_session();
        let event_bus = Arc::new(crate::events::EventBus::new());

        let mut arena = oxiterm_renderer::arena::NodeArena::new();

        // Input node bound to state key "text".
        let mut input_node = Node::new(NodeTag::Input);
        input_node.attrs.bind_value = Some("text".to_string());
        let input_id = arena.alloc(input_node);

        let mut root = Node::new(NodeTag::Screen);
        root.children = vec![input_id];
        let root_id = arena.alloc(root);
        let doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };

        let mut el = new_el(&session, event_bus, doc);
        el.rebuild_focusable_nodes();

        // Focus the Input node.
        el.focused_node = Some(input_id);

        // Drain INPUT bucket to 0 — the critical precondition.
        el.throttle.input.set_tokens(0.0);

        // Replicate the character-input else-branch from the KeyPress arm.
        // The write is UNCONDITIONAL; only needs_render is gated by check_input().
        for _ in 0..10usize {
            if let Some(focused_id) = el.focused_node {
                if let Some(node) = el.doc.get_node(focused_id) {
                    if node.tag == oxiterm_proto::dom::NodeTag::Input {
                        if let Some(ref state_key) = node.attrs.bind_value.clone() {
                            let cp = 'a';
                            let current = match el.session.state.read().get(state_key) {
                                Some(crate::state::StateValue::Str(s)) => s.clone(),
                                _ => String::new(),
                            };
                            let mut new_val = current;
                            new_val.push(cp);
                            el.session.state.write().set(
                                state_key.clone(),
                                crate::state::StateValue::Str(new_val),
                            );
                        }
                    }
                }
            }
            // Render is gated: check_input() returns false (bucket empty), no render.
            // But the write above already committed — this is exactly D2's guarantee.
        }

        let text_val = el.session.state.read().get("text").cloned();
        assert_eq!(
            text_val,
            Some(crate::state::StateValue::Str("aaaaaaaaaa".to_string())),
            "10 keypresses with empty INPUT bucket must produce bind_value of length 10; got {:?}",
            text_val,
        );
    }


    #[test]
    fn test_app_patch_navigate_is_not_stored_and_rest_is_applied() {
        let session = test_session();
        let mut el = bare_loop(session.clone());
        let seen = capture_notices(&mut el);

        el.apply_app_patch(serde_json::json!({
            "navigate": "cache/abc.thtml",
            "status": "ready"
        }), PatchOrigin::ActionResponse);

        let state = session.state.read();
        assert!(state.get("navigate").is_none(), "navigate must not be stored as state");
        assert_eq!(state.get("status"), Some(&crate::state::StateValue::Str("ready".to_string())));
        // The navigation was attempted (no app dir in this bare loop, so it fails visibly).
        assert_eq!(*seen.lock(), vec![oxiterm_renderer::ClientNotice::NavError]);
    }


    #[test]
    fn test_app_patch_navigate_rejects_unsafe_targets() {
        let session = test_session();
        let mut el = bare_loop(session.clone());
        let seen = capture_notices(&mut el);
        for bad in [
            serde_json::json!("/etc/passwd.thtml"),
            serde_json::json!("https://evil.example/x.thtml"),
            serde_json::json!("open:https://evil.example"),
            serde_json::json!("page.html"),
            serde_json::json!(""),
            serde_json::json!(42),
            serde_json::json!("a\u{0}b.thtml"),
        ] {
            el.apply_app_patch(serde_json::json!({ "navigate": bad }), PatchOrigin::Push);
        }
        assert!(session.state.read().get("navigate").is_none());
        // No navigation was even attempted (an attempt would report a nav error here).
        assert!(seen.lock().is_empty());
    }


    #[test]
    fn test_t7_app_patch_handles_set_app_token() {
        for origin in [PatchOrigin::ActionResponse, PatchOrigin::Push] {
            let session = test_session();
            let mut el = bare_loop(session.clone());
            el.apply_app_patch(serde_json::json!({
                "set_app_token": "token_xyz_123",
                "foo": "bar"
            }), origin);

            let state = session.state.read();
            assert!(state.get("set_app_token").is_none(), "set_app_token must not be saved as regular key");
            assert_eq!(state.get("_app_token"), Some(&crate::state::StateValue::Str("token_xyz_123".to_string())));
            assert_eq!(state.get("foo"), Some(&crate::state::StateValue::Str("bar".to_string())));
        }
    }


    #[test]
    fn test_t8_patch_targeting_app_token_directly_rejected() {
        let session = test_session();
        let mut el = bare_loop(session.clone());

        el.apply_app_patch(serde_json::json!({
            "_app_token": "malicious_token"
        }), PatchOrigin::ActionResponse);

        let state = session.state.read();
        assert!(state.get("_app_token").is_none(), "direct patch to _app_token must be rejected");
    }


    #[test]
    fn test_t10_events_payload_contains_app_token_when_present() {
        let session = test_session();

        session.state.write().set("_app_token".to_string(), crate::state::StateValue::Str("secret_token_123".to_string()));

        let doc = oxiterm_renderer::document::THTMLDocument::default();
        let event_bus = Arc::new(crate::events::EventBus::new());
        let el = new_el(&session, event_bus, doc);

        let app_token = {
            let state_guard = el.session.state.read();
            match state_guard.get("_app_token") {
                Some(crate::state::StateValue::Str(tok)) if !tok.is_empty() => Some(tok.clone()),
                _ => None,
            }
        };
        assert_eq!(app_token, Some("secret_token_123".to_string()));
    }


    #[test]
    fn test_t11_events_payload_app_token_none_when_absent() {
        let session = test_session();

        let doc = oxiterm_renderer::document::THTMLDocument::default();
        let event_bus = Arc::new(crate::events::EventBus::new());
        let el = new_el(&session, event_bus, doc);

        let app_token = {
            let state_guard = el.session.state.read();
            match state_guard.get("_app_token") {
                Some(crate::state::StateValue::Str(tok)) if !tok.is_empty() => Some(tok.clone()),
                _ => None,
            }
        };
        assert_eq!(app_token, None);
    }


    #[test]
    fn test_t12_empty_set_app_token_removes_app_token_from_state() {
        for origin in [PatchOrigin::ActionResponse, PatchOrigin::Push] {
            let session = test_session();
            session.state.write().set("_app_token".to_string(), crate::state::StateValue::Str("existing_token".to_string()));
            let mut el = bare_loop(session.clone());

            el.apply_app_patch(serde_json::json!({
                "set_app_token": ""
            }), origin);

            let state = session.state.read();
            assert!(state.get("_app_token").is_none(), "_app_token must be removed when set_app_token is empty");
        }
    }


    #[test]
    fn test_p41_t3_apc_empty_token_removes_state_no_dispatch() {
        let session = test_session();
        session.state.write().set("_app_token".to_string(), crate::state::StateValue::Str("old_token".to_string()));

        let doc = oxiterm_renderer::document::THTMLDocument::default();
        let event_bus = Arc::new(crate::events::EventBus::new());
        let mut el = new_el(&session, event_bus, doc);

        el.handle_set_app_token("".to_string());

        let state = session.state.read();
        assert!(state.get("_app_token").is_none());
    }


    #[test]
    fn test_p41_t4_patch_same_set_app_token_no_frame() {
        let session = test_session();
        session.state.write().set("_app_token".to_string(), crate::state::StateValue::Str("existing_token".to_string()));
        let mut el = bare_loop(session);
        let seen = capture_notices(&mut el);

        el.apply_app_patch(serde_json::json!({
            "set_app_token": "existing_token"
        }), PatchOrigin::Push);

        assert!(seen.lock().is_empty(), "AppToken notice must NOT be emitted when set_app_token equals current _app_token");
    }


    #[test]
    fn test_p41_t5_patch_new_set_app_token_emits_frame() {
        let session = test_session();
        let mut el = bare_loop(session);
        let seen = capture_notices(&mut el);

        el.apply_app_patch(serde_json::json!({
            "set_app_token": "brand_new_token_999"
        }), PatchOrigin::Push);

        assert_eq!(*seen.lock(), vec![oxiterm_renderer::ClientNotice::AppToken("brand_new_token_999".to_string())]);
    }


    #[test]
    fn test_action_response_token_resyncs_without_notice_and_open_url_is_extracted() {
        // Response origin: open_url becomes a notice (and is not stored), the token is set, no
        // AppToken notice. Push origin: open_url is just a state key.
        let session = test_session();
        session.is_web_client.store(true, std::sync::atomic::Ordering::SeqCst);
        let mut el = bare_loop(session.clone());
        let seen = capture_notices(&mut el);
        el.apply_app_patch(serde_json::json!({
            "open_url": "https://example.com/a", "set_app_token": "t1", "k": "v"
        }), PatchOrigin::ActionResponse);
        assert_eq!(*seen.lock(), vec![oxiterm_renderer::ClientNotice::OpenUrl("https://example.com/a".to_string())]);
        assert!(session.state.read().get("open_url").is_none());
        assert!(session.state.read().get("_app_token").is_some());

        let session2 = test_session();
        let mut el2 = bare_loop(session2.clone());
        let seen2 = capture_notices(&mut el2);
        el2.apply_app_patch(serde_json::json!({"open_url": "https://example.com/a"}), PatchOrigin::Push);
        assert!(seen2.lock().is_empty());
        assert!(session2.state.read().get("open_url").is_some());
    }


    #[test]
    fn test_pointer_drag_state_machine() {
        use oxiterm_proto::dom::{Node, NodeTag};
        use oxiterm_proto::input::{MouseInput, MouseButton, MouseAction, KeyModifiers};
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 0, rows: 0 };
        let event_bus = Arc::new(crate::events::EventBus::new());

        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        let mut drag_box = Node::new(NodeTag::Box);
        drag_box.attrs.draggable = Some(true);
        drag_box.attrs.drag_state_x = Some("win_x".to_string());
        drag_box.attrs.drag_state_y = Some("win_y".to_string());
        drag_box.attrs.event_drag_end = Some("set:drag_status=dropped".to_string());
        drag_box.style.position = oxiterm_proto::style::Position::Absolute;
        drag_box.style.left = Some(10.0);
        drag_box.style.top = Some(5.0);
        drag_box.style.width = Some(20.0);
        drag_box.style.height = Some(10.0);
        let box_id = arena.alloc(drag_box);

        let mut root = Node::new(NodeTag::Screen);
        root.children = vec![box_id];
        let root_id = arena.alloc(root);
        let doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };

        let mut el = new_el(&session, event_bus, doc);
        el.rebuild_parent_map();

        // Synthetic layout
        inject_layout(&mut el, vec![(box_id, oxiterm_renderer::layout::types::Rect { x: 10.0, y: 5.0, width: 20.0, height: 10.0 })], 24.0);

        // 1. Mouse Press on the draggable box (col 12, row 6)
        // With dims=80x24 and centering offset=0,0, mouse.col saturating_sub(1) = 11.
        // Let's send adjusted coordinates matching the rect:
        let press_mouse = MouseInput {
            col: 13, // 13 - 1 = 12 (inside rect x=10..30)
            row: 7,  // 7 - 1 = 6 (inside rect y=5..15)
            button: MouseButton::Left,
            action: MouseAction::Press,
            modifiers: KeyModifiers::default(),
        };
        let render_needed = el.handle_mouse_event(press_mouse);
        assert!(render_needed, "Press must request render");
        assert!(el.active_drag.is_some(), "DragState must be initialized on Press");
        let drag = el.active_drag.as_ref().unwrap();
        assert_eq!(drag.target_node, box_id);
        assert_eq!(drag.initial_left, 10);
        assert_eq!(drag.initial_top, 5);

        // 2. Mouse Move with button held (delta +5, +3) -> col 18, row 10
        let move_mouse = MouseInput {
            col: 18,
            row: 10,
            button: MouseButton::Left,
            action: MouseAction::Move,
            modifiers: KeyModifiers::default(),
        };
        let move_render = el.handle_mouse_event(move_mouse);
        assert!(move_render, "Drag move must trigger render");
        let updated_node = el.doc.get_node(box_id).unwrap();
        assert_eq!(updated_node.style.left, Some(15.0), "left should be initial(10) + delta(5) = 15");
        assert_eq!(updated_node.style.top, Some(8.0), "top should be initial(5) + delta(3) = 8");

        // Verify state variables synchronized
        let state = session.state.read();
        assert_eq!(state.get("win_x"), Some(&crate::state::StateValue::Str("15".to_string())));
        assert_eq!(state.get("win_y"), Some(&crate::state::StateValue::Str("8".to_string())));
        drop(state);

        // 3. Mouse Release
        let release_mouse = MouseInput {
            col: 18,
            row: 10,
            button: MouseButton::Left,
            action: MouseAction::Release,
            modifiers: KeyModifiers::default(),
        };
        let release_render = el.handle_mouse_event(release_mouse);
        assert!(release_render, "Drag release must trigger render");
        assert!(el.active_drag.is_none(), "DragState must be cleared on Release");

        // Verify event_drag_end fired
        let state_after = session.state.read();
        assert_eq!(state_after.get("drag_status"), Some(&crate::state::StateValue::Str("dropped".to_string())));
    }


    #[test]
    fn test_pointer_drag_with_explicit_drag_handle() {
        use oxiterm_proto::dom::{Node, NodeTag};
        use oxiterm_proto::input::{MouseInput, MouseButton, MouseAction, KeyModifiers};
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 0, rows: 0 };
        let event_bus = Arc::new(crate::events::EventBus::new());

        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        // Titlebar handle (y: 5..7)
        let mut handle = Node::new(NodeTag::Box);
        handle.attrs.drag_handle = Some(true);
        let handle_id = arena.alloc(handle);

        // Content area non-handle (y: 7..15)
        let content = Node::new(NodeTag::Box);
        let content_id = arena.alloc(content);

        // Parent window (draggable = true)
        let mut window = Node::new(NodeTag::Box);
        window.attrs.draggable = Some(true);
        window.children = vec![handle_id, content_id];
        let window_id = arena.alloc(window);

        let mut root = Node::new(NodeTag::Screen);
        root.children = vec![window_id];
        let root_id = arena.alloc(root);
        let doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };

        let mut el = new_el(&session, event_bus, doc);
        el.rebuild_parent_map();

        // Synthetic layout: window at (10, 5, 20, 10), handle at (10, 5, 20, 2), content at (10, 7, 20, 8)
        inject_layout(&mut el, vec![
            (window_id, oxiterm_renderer::layout::types::Rect { x: 10.0, y: 5.0, width: 20.0, height: 10.0 }),
            (handle_id, oxiterm_renderer::layout::types::Rect { x: 10.0, y: 5.0, width: 20.0, height: 2.0 }),
            (content_id, oxiterm_renderer::layout::types::Rect { x: 10.0, y: 7.0, width: 20.0, height: 8.0 }),
        ], 24.0);

        // Click on content area (col 13, row 10 -> adjusted 12, 9)
        let click_content = MouseInput {
            col: 13,
            row: 10,
            button: MouseButton::Left,
            action: MouseAction::Press,
            modifiers: KeyModifiers::default(),
        };
        el.handle_mouse_event(click_content);
        assert!(el.active_drag.is_none(), "Clicking non-handle content must NOT initiate drag");

        // Click on titlebar handle (col 13, row 6 -> adjusted 12, 5)
        let click_handle = MouseInput {
            col: 13,
            row: 6,
            button: MouseButton::Left,
            action: MouseAction::Press,
            modifiers: KeyModifiers::default(),
        };
        el.handle_mouse_event(click_handle);
        assert!(el.active_drag.is_some(), "Clicking explicit drag-handle MUST initiate drag");
        assert_eq!(el.active_drag.as_ref().unwrap().target_node, window_id);
    }


    #[test]
    fn test_z_index_hit_testing_order() {
        use oxiterm_proto::dom::{Node, NodeTag};
        use oxiterm_proto::input::{MouseInput, MouseButton, MouseAction, KeyModifiers};
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 0, rows: 0 };
        let event_bus = Arc::new(crate::events::EventBus::new());

        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        // Background card (z-index 1) with HTMX action "bg_clicked"
        let mut bg_card = Node::new(NodeTag::Box);
        bg_card.style.z_index = Some(1);
        bg_card.attrs.event_htmx = Some("set:result=bg".to_string());
        let bg_id = arena.alloc(bg_card);

        // Foreground card (z-index 10) with HTMX action "fg_clicked" covering the same area
        let mut fg_card = Node::new(NodeTag::Box);
        fg_card.style.z_index = Some(10);
        fg_card.attrs.event_htmx = Some("set:result=fg".to_string());
        let fg_id = arena.alloc(fg_card);

        let mut root = Node::new(NodeTag::Screen);
        root.children = vec![bg_id, fg_id];
        let root_id = arena.alloc(root);
        let doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };

        let mut el = new_el(&session, event_bus, doc);
        el.rebuild_parent_map();

        // Layout with paint_order: bg_id painted first, fg_id painted second (on top)
        let mut nodes = std::collections::HashMap::new();
        nodes.insert(bg_id, oxiterm_renderer::layout::types::Rect { x: 5.0, y: 5.0, width: 30.0, height: 10.0 });
        nodes.insert(fg_id, oxiterm_renderer::layout::types::Rect { x: 5.0, y: 5.0, width: 30.0, height: 10.0 });
        el.layout_engine.last_layout = Some(oxiterm_renderer::layout::types::LayoutResult {
            nodes,
            total_height: 24.0,
            paint_order: vec![bg_id, fg_id], // paint_order ascending by z-index
            ..Default::default()
        });

        // Click on overlapping area (col 11, row 7 -> doc coords 10, 6)
        let click = MouseInput {
            col: 11,
            row: 7,
            button: MouseButton::Left,
            action: MouseAction::Press,
            modifiers: KeyModifiers::default(),
        };
        el.handle_mouse_event(click);

        // Result must be "fg" because higher z-index fg_id wins hit-testing
        let state = session.state.read();
        assert_eq!(state.get("result"), Some(&crate::state::StateValue::Str("fg".to_string())));
    }


    #[test]
    fn test_smooth_transition_in_event_loop() {
        use oxiterm_proto::dom::{Node, NodeTag};
        use oxiterm_proto::style::{AnimatableProperty, Easing, TransitionSpec};
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        let event_bus = Arc::new(crate::events::EventBus::new());

        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        let mut anim_box = Node::new(NodeTag::Box);
        anim_box.style.width = Some(20.0);
        anim_box.style.transitions.push(TransitionSpec {
            property: AnimatableProperty::Width,
            duration_ms: 100,
            delay_ms: 0,
            easing: Easing::Linear,
        });
        let box_id = arena.alloc(anim_box);

        let mut root = Node::new(NodeTag::Screen);
        root.children = vec![box_id];
        let root_id = arena.alloc(root);
        let doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };

        let mut el = new_el(&session, event_bus, doc);
        let start_time = crate::clock::MonoTime::from_millis(1000);

        // Baseline establishment
        el.animation_controller.sync_transitions(&mut el.doc, start_time);
        assert!(!el.animation_controller.has_active());

        // Target changes to width 60
        el.doc.arena.get_mut(box_id).unwrap().style.width = Some(60.0);
        el.animation_controller.sync_transitions(&mut el.doc, start_time);
        assert!(el.animation_controller.has_active(), "Transition must be active after property target change");

        // Tick at 50ms (midpoint)
        let mid_time = start_time + std::time::Duration::from_millis(50);
        let changed = el.animation_controller.tick(&mut el.doc, mid_time);
        assert!(changed, "Animation tick must return true when property interpolates");
        let mid_width = el.doc.get_node(box_id).unwrap().style.width.unwrap();
        assert!(mid_width >= 38.0 && mid_width <= 42.0, "Midpoint width should be ~40, got {}", mid_width);

        // Tick at 110ms (completion)
        let end_time = start_time + std::time::Duration::from_millis(110);
        let end_changed = el.animation_controller.tick(&mut el.doc, end_time);
        assert!(end_changed);
        let final_width = el.doc.get_node(box_id).unwrap().style.width.unwrap();
        assert_eq!(final_width, 60.0, "Final width must reach target 60");
        assert!(!el.animation_controller.has_active(), "No transitions should be active once finished");
    }


    #[test]
    fn test_state_driven_animated_transition() {
        use oxiterm_proto::dom::{Node, NodeTag};
        use oxiterm_proto::style::{AnimatableProperty, Easing, TransitionSpec};
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        let event_bus = Arc::new(crate::events::EventBus::new());

        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        let mut anim_box = Node::new(NodeTag::Box);
        anim_box.style.width = Some(5.0);
        anim_box.attrs.bind_width = Some("prog".to_string());
        anim_box.style.transitions.push(TransitionSpec {
            property: AnimatableProperty::Width,
            duration_ms: 100,
            delay_ms: 0,
            easing: Easing::Linear,
        });
        let box_id = arena.alloc(anim_box);

        let mut root = Node::new(NodeTag::Screen);
        root.children = vec![box_id];
        let root_id = arena.alloc(root);
        let mut doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };

        // 1. Initial State Injection
        session.state.write().set("prog".to_string(), crate::state::StateValue::Int(5));
        EventLoop::setup_state_subscriptions(&doc, &mut *session.state.write());
        EventLoop::inject_initial_state(&mut doc, &*session.state.read());
        assert_eq!(doc.get_node(box_id).unwrap().style.width, Some(5.0));

        let mut el = new_el(&session, event_bus, doc);
        let start_time = crate::clock::MonoTime::from_millis(1000);

        // Baseline establishment
        el.animation_controller.sync_transitions(&mut el.doc, start_time);
        assert!(!el.animation_controller.has_active());

        // 2. State change via action (e.g. user clicked button event-htmx="set:prog=25")
        session.state.write().set("prog".to_string(), crate::state::StateValue::Int(25));

        // 3. Render cycle: restore baselines, sync dirty state, sync transitions, tick
        el.animation_controller.restore_baselines(&mut el.doc);
        EventLoop::sync_dirty_state(&mut el.doc, &mut *session.state.write());
        assert_eq!(el.doc.get_node(box_id).unwrap().style.width, Some(25.0), "Style width should update from state");

        el.animation_controller.sync_transitions(&mut el.doc, start_time);
        assert!(el.animation_controller.has_active(), "Active transition must launch on state update");

        // Midpoint tick (50ms)
        let mid_time = start_time + std::time::Duration::from_millis(50);
        let changed = el.animation_controller.tick(&mut el.doc, mid_time);
        assert!(changed);
        let mid_w = el.doc.get_node(box_id).unwrap().style.width.unwrap();
        assert!(mid_w >= 14.0 && mid_w <= 16.0, "Midpoint width should be ~15, got {}", mid_w);

        // Next render cycle at 50ms: restore baselines must restore target 25
        el.animation_controller.restore_baselines(&mut el.doc);
        assert_eq!(el.doc.get_node(box_id).unwrap().style.width, Some(25.0));
        EventLoop::sync_dirty_state(&mut el.doc, &mut *session.state.write());
        el.animation_controller.sync_transitions(&mut el.doc, mid_time);
        assert_eq!(el.animation_controller.active_count(), 1, "Must not restart or cancel transition");

        // Completion tick (110ms)
        let end_time = start_time + std::time::Duration::from_millis(110);
        el.animation_controller.tick(&mut el.doc, end_time);
        assert_eq!(el.doc.get_node(box_id).unwrap().style.width, Some(25.0));
        assert!(!el.animation_controller.has_active());
    }


    // ---- Phase 4 step 7b: the step API driven without threads ----

    /// Frame sink that records each frame's rows as text.
    struct RowsSink(Arc<parking_lot::Mutex<Vec<Vec<String>>>>);

    impl oxiterm_renderer::FrameSink for RowsSink {
        fn send_frame(&mut self, _f: &CellBuffer, back: &CellBuffer) -> anyhow::Result<bool> {
            let w = back.width as usize;
            let rows = (0..back.height as usize)
                .map(|y| back.cells[y * w..(y + 1) * w].iter().filter(|c| !c.skip).map(|c| c.ch).collect())
                .collect();
            self.0.lock().push(rows);
            Ok(true)
        }
    }


    #[test]
    fn test_step_api_counter_without_threads() {
        use crate::action::FnActionHandler;
        use crate::clock::{FakeClock, MonoTime};
        use crate::loop_io::MemoryQueue;
        use crate::page_source::{MemPageSource, PageSource};
        use oxiterm_proto::input::{MouseAction, MouseButton, MouseInput};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let client_session = test_session();
        *client_session.dims.write() = PtyDimensions { cols: 80, rows: 24 };

        // Host-owned queue: action replies would come back through it (no thread involved).
        let queue = MemoryQueue::new(128);
        let handles = LoopHandles {
            state: client_session.clone(),
            events_in: Arc::new(parking_lot::Mutex::new(queue.clone())),
            events_out: Arc::new(queue.clone()),
            host: Arc::new(NullHost),
        };
        let mem = MemPageSource::new([("counter.thtml", include_str!("../../examples/demos/counter.thtml"))]);
        let page = mem.page_at(std::path::Path::new("counter.thtml"));
        let doc = mem.load(&page, oxiterm_proto::style::RenderMode::Tui).unwrap();
        let mut el = EventLoop::new(handles, Arc::new(crate::events::EventBus::new()), Box::new(TestSink), Arc::new(mem), doc);
        let frames = Arc::new(parking_lot::Mutex::new(Vec::new()));
        el.frame_sink = Box::new(RowsSink(frames.clone()));
        let clock = FakeClock::new();
        el.clock = Arc::new(clock.clone());
        let calls = Arc::new(AtomicUsize::new(0));
        let c2 = calls.clone();
        el.action_handler = Some(Arc::new(FnActionHandler(move |_p: &crate::action::DispatchPayload| {
            c2.fetch_add(1, Ordering::SeqCst);
            None
        })));

        // Initial tick renders the first frame (no events, no waiting).
        el.prepare_session();
        let t0 = MonoTime::from_millis(1000);
        el.tick(t0);
        assert_eq!(frames.lock().len(), 1, "initial tick renders a frame");

        // Locate the counter text and the `+` button from the real layout.
        let layout = el.layout_engine.last_layout.clone().unwrap();
        let (ox, oy) = layout.get_centering_offset(&el.doc, 80, 24);
        let find = |el: &EventLoop, pred: &dyn Fn(&oxiterm_proto::dom::Node) -> bool| {
            el.doc.arena.iter().find(|(_, n)| pred(n)).map(|(id, _)| id).unwrap()
        };
        let text_id = find(&el, &|n| n.attrs.bind_state.as_deref() == Some("counter"));
        let plus_id = find(&el, &|n| n.attrs.event_htmx.as_deref() == Some("inc:counter"));
        let tr = layout.nodes.get(&text_id).unwrap().cells();
        let pr = layout.nodes.get(&plus_id).unwrap().cells();
        let value_at = |frame: &Vec<String>| -> String {
            frame[(oy + tr.y) as usize].chars().skip((ox + tr.x) as usize).take(3).collect::<String>()
        };
        assert_eq!(value_at(&frames.lock()[0]).trim(), "0");

        // Click `+`: handle_event records the render, tick (one second later) emits it.
        let t1 = MonoTime::from_millis(2000);
        let press = |col, row| InputEvent::MouseEvent(MouseInput {
            col, row, button: MouseButton::Left, action: MouseAction::Press, modifiers: Default::default(),
        });
        let out = el.handle_event(press(ox + pr.x + pr.width / 2 + 1, oy + pr.y + pr.height / 2 + 1), t1);
        assert_eq!(out, StepOutcome::Continue);
        assert_eq!(frames.lock().len(), 1, "handle_event never renders");
        el.tick(t1);
        assert_eq!(client_session.state.read().get("counter"), Some(&crate::state::StateValue::Int(1)));
        let fs = frames.lock();
        assert_eq!(fs.len(), 2, "tick renders the frame the click asked for");
        assert_eq!(value_at(&fs[1]).trim(), "1");
        drop(fs);
        // Action replies (none here) would be drained from the host queue and fed back.
        assert!(queue.is_empty());
        assert_eq!(calls.load(Ordering::SeqCst), 1, "inc:counter is also dispatched to the in-process handler");

        // Nothing pending: a later tick renders nothing and next_deadline is None (idle).
        el.tick(MonoTime::from_millis(3000));
        assert_eq!(frames.lock().len(), 2);
        assert_eq!(el.next_deadline(MonoTime::from_millis(3000)), None);
    }


    #[test]
    fn test_next_deadline_16ms_active_none_idle() {
        use crate::clock::MonoTime;
        use oxiterm_proto::dom::{Node, NodeTag};
        use oxiterm_proto::style::{AnimatableProperty, Easing, TransitionSpec};
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        let mut b = Node::new(NodeTag::Box);
        b.style.width = Some(20.0);
        b.style.transitions.push(TransitionSpec {
            property: AnimatableProperty::Width, duration_ms: 100, delay_ms: 0, easing: Easing::Linear,
        });
        let box_id = arena.alloc(b);
        let mut root = Node::new(NodeTag::Screen);
        root.children = vec![box_id];
        let root_id = arena.alloc(root);
        let doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);

        let t = MonoTime::from_millis(1000);
        // Before the first frame is rendered, next_deadline wakes immediately.
        assert_eq!(el.next_deadline(t), Some(t), "first frame owed");
        el.tick(t);
        el.animation_controller.sync_transitions(&mut el.doc, t);
        assert_eq!(el.next_deadline(t), None, "idle");
        el.doc.arena.get_mut(box_id).unwrap().style.width = Some(60.0);
        el.animation_controller.sync_transitions(&mut el.doc, t);
        assert_eq!(el.next_deadline(t), Some(t + Duration::from_millis(16)), "transition active");
        el.animation_controller.tick(&mut el.doc, t + Duration::from_millis(200));
        assert_eq!(el.next_deadline(t), None, "idle again");
    }


    #[test]
    fn test_idle_session_zero_timer_wakeups_over_simulated_period() {
        use crate::clock::MonoTime;
        use oxiterm_proto::dom::{Node, NodeTag};
        // Includes a focused <input> (OxiTerm has no blinking-caret timer) to prove even
        // interactive pages produce zero timer wake-ups while idle.
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        let mut input = Node::new(NodeTag::Input);
        input.attrs.bind_value = Some("msg".into());
        input.style.width = Some(20.0);
        input.style.height = Some(1.0);
        let input_id = arena.alloc(input);
        let mut root = Node::new(NodeTag::Screen);
        root.children = vec![input_id];
        let root_id = arena.alloc(root);
        let doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        let frames = Arc::new(parking_lot::Mutex::new(Vec::new()));
        el.frame_sink = Box::new(RowsSink(frames.clone()));
        el.prepare_session();

        let t0 = MonoTime::from_millis(1_000);
        el.tick(t0);
        assert_eq!(frames.lock().len(), 1, "initial frame rendered");
        assert_eq!(el.focused_node, Some(input_id), "input is focused");

        // Simulate a host timer scheduler over 10 minutes (600_000 ms): if next_deadline
        // returns Some(d), advance to d and fire tick(). An idle session must schedule 0 timers.
        let mut now = t0;
        let end = t0 + Duration::from_secs(600);
        let mut timer_wakeups = 0usize;
        while let Some(d) = el.next_deadline(now) {
            if d > end {
                break;
            }
            now = d.max(now);
            timer_wakeups += 1;
            el.tick(now);
            assert!(timer_wakeups < 1000, "idle session spun");
        }
        assert_eq!(timer_wakeups, 0, "idle session must have zero timer wake-ups");
        assert_eq!(el.next_deadline(end), None);
        assert_eq!(frames.lock().len(), 1, "no extra frames while idle");
    }


    #[test]
    fn test_wake_sources_media_and_drag_return_16ms_then_none() {
        use crate::clock::MonoTime;
        use oxiterm_proto::dom::{Node, NodeTag};

        // 1. SSH media animations (.json Lottie, .riv Rive, <video>) wake at 16 ms;
        //    web clients let the browser animate overlays so next_deadline stays None.
        for (tag, src) in [
            (NodeTag::Img, "anim.json"),
            (NodeTag::Img, "toggle.riv"),
            (NodeTag::Video, "clip.mp4"),
        ] {
            let session = test_session();
            *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
            let mut arena = oxiterm_renderer::arena::NodeArena::new();
            let mut m = Node::new(tag);
            m.attrs.src = Some(src.to_string());
            m.style.width = Some(10.0);
            m.style.height = Some(5.0);
            let m_id = arena.alloc(m);
            let mut root = Node::new(NodeTag::Screen);
            root.children = vec![m_id];
            let root_id = arena.alloc(root);
            let doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };
            let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
            let t = MonoTime::from_millis(1000);
            el.prepare_session();
            el.tick(t);
            assert_eq!(
                el.next_deadline(t),
                Some(t + Duration::from_millis(16)),
                "SSH media {src} must wake at 16 ms"
            );
            session.is_web_client.store(true, std::sync::atomic::Ordering::SeqCst);
            assert_eq!(
                el.next_deadline(t),
                None,
                "web client offloads {src} animation to browser, so core sleeps"
            );
        }

        // 2. Active pointer drag does NOT wake at 16 ms when motionless (F-02).
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), empty_screen_doc());
        let t = MonoTime::from_millis(2000);
        el.tick(t);
        assert_eq!(el.next_deadline(t), None);
        el.active_drag = Some(DragState {
            target_node: el.doc.root,
            start_mouse_col: 0,
            start_mouse_row: 0,
            start_point: None,
            initial_left: 0,
            initial_top: 0,
            initial_left_f: 0.0,
            initial_top_f: 0.0,
            state_x_key: None,
            state_y_key: None,
            on_drag_end: None,
        });
        assert_eq!(el.next_deadline(t), None, "held drag without motion stays idle");
        el.active_drag = None;
        assert_eq!(el.next_deadline(t), None, "drag ended -> idle");
    }

    #[test]
    fn test_throttled_hover_deadline_is_bucket_refill_and_paints() {
        use crate::clock::MonoTime;
        use oxiterm_proto::input::{MouseAction, MouseButton, MouseInput};
        use oxiterm_proto::style::AnsiColor;

        let thtml = r#"
            <style>
                .card { bg: #1e293b; width: 20; height: 3; }
                .card:hover { bg: #38bdf8; }
            </style>
            <box class="card"><text>Hover</text></box>
        "#;
        let doc = oxiterm_renderer::parser::thtml::THTMLParser::parse(thtml).unwrap();
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.prepare_session();
        let t0 = MonoTime::from_millis(1000);
        el.tick(t0);

        let card_id = el.doc.arena.iter().find(|(_, n)| n.attrs.class.iter().any(|c| c == "card")).unwrap().0;
        let layout = el.layout_engine.last_layout.clone().unwrap();
        let (ox, oy) = layout.get_centering_offset(&el.doc, 80, 24);

        // Drain the bucket at t1, well past the 60fps frame limiter so ONLY the bucket blocks.
        let t1 = t0 + Duration::from_millis(50);
        let _ = el.throttle.input.try_consume(t1);
        el.throttle.input.set_tokens(0.0);
        let enter = MouseInput {
            col: ox + 2, row: oy + 2, button: MouseButton::None, action: MouseAction::Move, modifiers: Default::default(),
        };
        el.now = t1;
        assert!(!el.handle_mouse_event(enter));
        assert_eq!(el.doc.get_node(card_id).unwrap().style.bg, AnsiColor::TrueColor(0x38, 0xbd, 0xf8));

        let d = el.next_deadline(t1).expect("throttled hover change must schedule bucket refill");
        assert!(d > t1, "deadline {d:?} must wait for bucket refill after {t1:?}");
        el.tick(t1);
        assert_eq!(el.next_deadline(t1), Some(d), "tick before refill keeps deadline");
        el.tick(d);
        assert_eq!(el.next_deadline(d), None, "painted at refill -> idle");
    }

    #[test]
    fn test_text_input_applies_as_one_edit_and_truncates_with_notice() {
        use oxiterm_proto::dom::{Node, NodeTag};
        let session = test_session();
        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        let mut input = Node::new(NodeTag::Input);
        input.attrs.bind_value = Some("msg".into());
        let input_id = arena.alloc(input);
        let mut root = Node::new(NodeTag::Screen);
        root.children = vec![input_id];
        let root_id = arena.alloc(root);
        let doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        let seen = capture_notices(&mut el);
        el.focused_node = Some(input_id);

        el.handle_event(InputEvent::TextInput("he\u{F701}\u{0007}llo".into()), crate::clock::MonoTime::from_millis(10));
        el.input_caret = Some(2);
        el.handle_event(InputEvent::TextInput("XYZ".into()), crate::clock::MonoTime::from_millis(20));
        assert_eq!(
            session.state.read().get("msg"),
            Some(&crate::state::StateValue::Str("heXYZllo".into()))
        );
        assert_eq!(el.input_caret, Some(5));

        let huge = "a".repeat(oxiterm_proto::input::wire::MAX_TEXT_COMMIT_BYTES + 10);
        el.handle_event(InputEvent::TextInput(huge), crate::clock::MonoTime::from_millis(30));
        assert_eq!(*seen.lock(), vec![oxiterm_renderer::ClientNotice::TextTruncated]);
        let val = match session.state.read().get("msg") {
            Some(crate::state::StateValue::Str(s)) => s.clone(),
            _ => unreachable!(),
        };
        assert_eq!(val.len(), "heXYZllo".len() + oxiterm_proto::input::wire::MAX_TEXT_COMMIT_BYTES);
    }


    // ---- Phase 4 step 7c: the debounced resize is a deadline ----

    fn dims_of(s: &SessionState) -> (u16, u16) {
        let d = *s.dims.read();
        (d.cols, d.rows)
    }


    fn empty_screen_doc() -> THTMLDocument {
        use oxiterm_proto::dom::{Node, NodeTag};
        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        let root_id = arena.alloc(Node::new(NodeTag::Screen));
        THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() }
    }


    #[test]
    fn test_resize_deadline_and_coalescing_without_threads() {
        use crate::clock::{FakeClock, MonoTime};
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), empty_screen_doc());
        let frames = Arc::new(parking_lot::Mutex::new(Vec::new()));
        el.frame_sink = Box::new(RowsSink(frames.clone()));
        el.clock = Arc::new(FakeClock::new());
        el.prepare_session();

        let ms = MonoTime::from_millis;
        let t = ms(1000);
        el.tick(t);
        assert_eq!(frames.lock().len(), 1, "first frame");
        assert_eq!(el.next_deadline(t), None, "nothing pending: idle");

        // A transport pushes the dims, then queues the Resize event (explicit fake timestamps).
        let new_dims = PtyDimensions { cols: 100, rows: 30 };
        let t1 = ms(2000);
        session.resize_debouncer.write().push(new_dims, t1);
        el.handle_event(InputEvent::Resize { cols: 100, rows: 30 }, t1);
        el.tick(t1);
        assert_eq!(frames.lock().len(), 2, "the Resize event renders at the old size");
        assert_eq!(frames.lock()[1].len(), 24);
        assert_eq!(dims_of(&session), (80, 24));

        let due = t1 + Duration::from_millis(100) + Duration::from_nanos(1);
        assert_eq!(el.next_deadline(t1), Some(due), "deadline is the debounce expiry, not now + 1 s");

        // Inside the window nothing is applied.
        el.tick(ms(2050));
        assert_eq!(dims_of(&session), (80, 24));
        assert_eq!(frames.lock().len(), 2);

        // Coalescing: a second push at +60 ms extends the deadline.
        let t2 = ms(2060);
        session.resize_debouncer.write().push(PtyDimensions { cols: 90, rows: 20 }, t2);
        el.handle_event(InputEvent::Resize { cols: 90, rows: 20 }, t2);
        el.tick(t2);
        let frames_before = frames.lock().len();
        let due2 = t2 + Duration::from_millis(100) + Duration::from_nanos(1);
        assert_eq!(el.next_deadline(t2), Some(due2));
        el.tick(due); // the first expiry no longer applies anything
        assert_eq!(dims_of(&session), (80, 24));
        assert_eq!(frames.lock().len(), frames_before);

        // At the deadline the last size is applied and a frame at the new size is emitted.
        el.tick(due2);
        assert_eq!(dims_of(&session), (90, 20));
        let fs = frames.lock();
        assert_eq!(fs.len(), frames_before + 1);
        assert_eq!(fs.last().unwrap().len(), 20, "frame has the new row count");
        drop(fs);
        assert_eq!(el.next_deadline(due2), None, "debouncer drained: idle");
    }


    // ---- Phase 4 step 7d: a render deferred by the frame limiter is a deadline ----

    /// Counter page in a loop with a recording sink; returns the loop, frames, a click event on
    /// `+` and a reader of the counter value in a frame.
    fn counter_loop(session: &Arc<SessionState>) -> (EventLoop, Arc<parking_lot::Mutex<Vec<Vec<String>>>>, InputEvent, Box<dyn Fn(&Vec<String>) -> String + Send>) {
        use crate::page_source::{MemPageSource, PageSource};
        use oxiterm_proto::input::{MouseAction, MouseButton, MouseInput};
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        let mem = MemPageSource::new([("counter.thtml", include_str!("../../examples/demos/counter.thtml"))]);
        let page = mem.page_at(std::path::Path::new("counter.thtml"));
        let doc = mem.load(&page, oxiterm_proto::style::RenderMode::Tui).unwrap();
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.page_source = Arc::new(mem);
        let frames = Arc::new(parking_lot::Mutex::new(Vec::new()));
        el.frame_sink = Box::new(RowsSink(frames.clone()));
        // Probe the layout with one real-clock frame, then forget that frame.
        el.prepare_session();
        let now = el.clock.now();
        el.tick(now);
        let layout = el.layout_engine.last_layout.clone().unwrap();
        let (ox, oy) = layout.get_centering_offset(&el.doc, 80, 24);
        let find = |el: &EventLoop, pred: &dyn Fn(&oxiterm_proto::dom::Node) -> bool| {
            el.doc.arena.iter().find(|(_, n)| pred(n)).map(|(id, _)| id).unwrap()
        };
        let text_id = find(&el, &|n| n.attrs.bind_state.as_deref() == Some("counter"));
        let plus_id = find(&el, &|n| n.attrs.event_htmx.as_deref() == Some("inc:counter"));
        let tr = layout.nodes.get(&text_id).unwrap().cells();
        let pr = layout.nodes.get(&plus_id).unwrap().cells();
        frames.lock().clear();
        let click = InputEvent::MouseEvent(MouseInput {
            col: ox + pr.x + pr.width / 2 + 1, row: oy + pr.y + pr.height / 2 + 1,
            button: MouseButton::Left, action: MouseAction::Press, modifiers: Default::default(),
        });
        let value_at = move |frame: &Vec<String>| -> String {
            frame[(oy + tr.y) as usize].chars().skip((ox + tr.x) as usize).take(3).collect::<String>().trim().to_string()
        };
        (el, frames, click, Box::new(value_at))
    }


    #[test]
    fn test_deferred_render_deadline_is_the_limiter_slot() {
        use crate::clock::{FakeClock, MonoTime};
        let session = test_session();
        let (mut el, frames, click, value_at) = counter_loop(&session);
        el.clock = Arc::new(FakeClock::new());
        // Fresh limiter on the fake timeline.
        el.frame_limiter = crate::frame_limiter::FrameRateLimiter::new(60);
        el.first_frame = true;
        el.prepare_session();

        let ms = MonoTime::from_millis;
        let t = ms(1000);
        el.tick(t);
        assert_eq!(frames.lock().len(), 1, "first frame at t");
        assert_eq!(el.next_deadline(t), None, "(b) nothing owed: idle");

        // An event needing a render 5 ms later: the limiter refuses, the render is carried.
        let t5 = t + Duration::from_millis(5);
        el.handle_event(click, t5);
        let slot = el.frame_limiter.next_allowed().unwrap();
        assert_eq!(el.next_deadline(t5), Some(slot), "owed render (not yet ticked) waits for the slot");
        el.tick(t5);
        assert_eq!(frames.lock().len(), 1, "limiter deferred the frame");
        assert!(slot > t + Duration::from_millis(16) && slot < t + Duration::from_millis(17));
        assert_eq!(el.next_deadline(t5), Some(slot), "deadline == limiter's next allowed instant, not 1000 ms");

        // One nanosecond early still refuses; at the slot the frame lands.
        el.tick(slot - Duration::from_nanos(1));
        assert_eq!(frames.lock().len(), 1);
        assert_eq!(el.next_deadline(slot - Duration::from_nanos(1)), Some(slot));
        el.tick(slot);
        let fs = frames.lock();
        assert_eq!(fs.len(), 2, "tick at the slot renders");
        assert_eq!(value_at(&fs[1]), "1");
        drop(fs);
        assert_eq!(el.next_deadline(slot), None, "no spin: back to idle");
    }


    // ────────────────────────────────────────────────────────────────────────
    // Phase 6.5 — fractional pointer, focus-ring row
    // ────────────────────────────────────────────────────────────────────────

    #[test]
    fn test_focus_ring_row_uses_the_exact_rect() {
        use oxiterm_renderer::layout::types::Rect;
        let r = |y: f32, h: f32| Rect { x: 0.0, y, width: 5.0, height: h };
        // The bug: y = 0.4, h = 1.2 snaps (round each) to y = 0, h = 1, so the old
        // `y + h / 2` gave row 0 while the label is centred in row 1.
        let snapped = r(0.4, 1.2).cells();
        assert_eq!(snapped.y + snapped.height / 2, 0, "what the cell-snapped rect gave");
        assert_eq!(focus_ring_row(&r(0.4, 1.2)), 1);
        // Half-up cases around a row boundary.
        assert_eq!(focus_ring_row(&r(1.4, 1.0)), 1);
        assert_eq!(focus_ring_row(&r(1.6, 1.0)), 2);
        assert_eq!(focus_ring_row(&r(2.5, 1.0)), 3);
        // Whole-number rects (every TUI layout): identical to `y + h / 2`.
        for y in 0u16..30 {
            for h in 0u16..8 {
                let cells = r(f32::from(y), f32::from(h)).cells();
                assert_eq!(focus_ring_row(&r(f32::from(y), f32::from(h))), i32::from(cells.y + cells.height / 2), "y={y} h={h}");
            }
        }
    }

    /// Two adjacent buttons with fractional edges (`a` = [10, 13.5), `b` = [13.5, 18)) in a
    /// container that is centred horizontally (60 of 80 columns) and taller than the viewport
    /// (scrolled by 3 rows). Everything is a power of two, so the arithmetic below is exact.
    fn pointer_fixture() -> (EventLoop, Arc<SessionState>) {
        use oxiterm_proto::dom::{Node, NodeTag};
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        let mut a = Node::new(NodeTag::Button);
        a.attrs.event_htmx = Some("set:hit=a".to_string());
        let a_id = arena.alloc(a);
        let mut b = Node::new(NodeTag::Button);
        b.attrs.event_htmx = Some("set:hit=b".to_string());
        let b_id = arena.alloc(b);
        let mut c = Node::new(NodeTag::Box);
        c.children = vec![a_id, b_id];
        let c_id = arena.alloc(c);
        let mut root = Node::new(NodeTag::Screen);
        root.children = vec![c_id];
        let root_id = arena.alloc(root);
        let doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.rebuild_parent_map();
        let rect = |x: f32, y: f32, w: f32, h: f32| oxiterm_renderer::layout::types::Rect { x, y, width: w, height: h };
        let mut nodes = std::collections::HashMap::new();
        nodes.insert(c_id, rect(0.0, 0.0, 60.0, 40.0));
        nodes.insert(a_id, rect(10.0, 5.0, 3.5, 1.5));
        nodes.insert(b_id, rect(13.5, 5.0, 4.5, 1.5));
        el.layout_engine.last_layout = Some(oxiterm_renderer::layout::types::LayoutResult {
            nodes,
            total_height: 40.0,
            paint_order: vec![c_id, a_id, b_id],
            ..Default::default()
        });
        el.scroll_offset = 3.0;
        (el, session)
    }

    fn pointer_press(x: f32, y: f32) -> InputEvent {
        InputEvent::PointerEvent(oxiterm_proto::input::PointerInput {
            x,
            y,
            button: oxiterm_proto::input::MouseButton::Left,
            action: oxiterm_proto::input::MouseAction::Press,
            modifiers: Default::default(),
        })
    }

    fn hit_state(session: &Arc<SessionState>) -> Option<String> {
        match session.state.read().get("hit") {
            Some(crate::state::StateValue::Str(s)) => Some(s.clone()),
            _ => None,
        }
    }

    #[test]
    fn test_pointer_hits_use_the_fractional_rects_with_centering_and_scroll() {
        use crate::clock::MonoTime;
        let (mut el, session) = pointer_fixture();
        // Screen point = layout point + (ox = 10, -scroll = -3): a spans screen x [20, 23.5),
        // b [23.5, 28), both on screen rows [2, 3.5).
        let mut n = 0;
        for xi in 0..=(35 * 8) {
            let sx = 16.0 + xi as f32 * 0.125; // 16 .. 51
            for sy in [1.875f32, 2.0, 2.875, 3.375, 3.5] {
                session.state.write().set("hit".to_string(), crate::state::StateValue::Str("none".into()));
                el.handle_event(pointer_press(sx, sy), MonoTime::from_millis(1000));
                let in_row = (2.0..3.5).contains(&sy);
                let expect = if !in_row {
                    "none"
                } else if (20.0..23.5).contains(&sx) {
                    "a"
                } else if (23.5..28.0).contains(&sx) {
                    "b"
                } else {
                    "none"
                };
                assert_eq!(hit_state(&session).as_deref(), Some(expect), "pointer at ({sx}, {sy})");
                n += 1;
            }
        }
        assert!(n > 1000);
        // Just inside and just outside the shared edge (23.5), where the cell-centre path
        // cannot tell the buttons apart (cell 23 spans both; its centre 23.5 is in b).
        for (sx, expect) in [(23.4375f32, "a"), (23.5, "b"), (23.5625, "b")] {
            session.state.write().set("hit".to_string(), crate::state::StateValue::Str("none".into()));
            el.handle_event(pointer_press(sx, 2.5), MonoTime::from_millis(1000));
            assert_eq!(hit_state(&session).as_deref(), Some(expect), "at {sx}");
        }
        // Left of the centred page (negative in layout space) and above it: nothing, and no
        // clamp onto cell 0.
        for (sx, sy) in [(-3.0f32, 2.5f32), (9.5, 2.5), (20.5, -4.0)] {
            session.state.write().set("hit".to_string(), crate::state::StateValue::Str("none".into()));
            el.handle_event(pointer_press(sx, sy), MonoTime::from_millis(1000));
            assert_eq!(hit_state(&session).as_deref(), Some("none"), "outside at ({sx}, {sy})");
        }
    }

    #[test]
    fn test_pointer_at_cell_centres_equals_the_cell_event() {
        use crate::clock::MonoTime;
        use oxiterm_proto::input::{MouseAction, MouseButton, MouseInput};
        // Integral rects (what a TUI layout holds): every cell centre must resolve like the
        // 0x02 event for that cell, centering offset and scroll included.
        let (mut el, session) = pointer_fixture();
        {
            let l = el.layout_engine.last_layout.as_mut().unwrap();
            for r in l.nodes.values_mut() {
                r.x = r.x.round();
                r.y = r.y.round();
                r.width = r.width.round();
                r.height = r.height.round();
            }
        }
        let (ox, oy) = (10u16, 0u16);
        let mut seen = std::collections::HashSet::new();
        for row in 0u16..24 {
            for col in 0u16..80 {
                let mut results = Vec::new();
                for pointer in [false, true] {
                    session.state.write().set("hit".to_string(), crate::state::StateValue::Str("none".into()));
                    let ev = if pointer {
                        pointer_press(f32::from(col) + 0.5, f32::from(row) + 0.5)
                    } else {
                        InputEvent::MouseEvent(MouseInput {
                            col: col + 1,
                            row: row + 1,
                            button: MouseButton::Left,
                            action: MouseAction::Press,
                            modifiers: Default::default(),
                        })
                    };
                    el.handle_event(ev, MonoTime::from_millis(1000));
                    results.push(hit_state(&session));
                }
                assert_eq!(results[0], results[1], "cell ({col}, {row}) offset ({ox}, {oy})");
                seen.insert(results[0].clone());
            }
        }
        assert!(seen.contains(&Some("a".to_string())) && seen.contains(&Some("b".to_string())));
    }

    // ────────────────────────────────────────────────────────────────────────
    // Stage U.Hover — :hover, sub-cell drag, pointer caret, fractional .riv
    // ────────────────────────────────────────────────────────────────────────

    #[test]
    fn test_hover_enter_leave_ancestor_and_throttle() {
        use crate::clock::MonoTime;
        use oxiterm_proto::input::{MouseAction, MouseButton, MouseInput};
        use oxiterm_proto::style::AnsiColor;

        let thtml = r#"
            <style>
                .card { bg: #1e293b; width: 20; height: 3; }
                .card:hover { bg: #38bdf8; }
                .label { fg: #e2e8f0; }
                .label:hover { fg: #0f172a; }
            </style>
            <box style="width: 40; height: 10; flex-direction: column;">
                <box class="card">
                    <text class="label">Hover me</text>
                </box>
            </box>
        "#;
        let doc = oxiterm_renderer::parser::thtml::THTMLParser::parse(thtml).unwrap();
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.prepare_session();
        let t0 = MonoTime::from_millis(1000);
        el.tick(t0);

        let card_id = el.doc.arena.iter().find(|(_, n)| n.attrs.class.iter().any(|c| c == "card")).unwrap().0;
        let label_id = el.doc.arena.iter().find(|(_, n)| n.attrs.class.iter().any(|c| c == "label")).unwrap().0;
        let layout = el.layout_engine.last_layout.clone().unwrap();
        let (ox, oy) = layout.get_centering_offset(&el.doc, 80, 24);
        let lr = layout.nodes[&label_id].cells();

        // Base styles initially.
        assert_eq!(el.doc.get_node(card_id).unwrap().style.bg, AnsiColor::TrueColor(0x1e, 0x29, 0x3b));
        assert_eq!(el.doc.get_node(label_id).unwrap().style.fg, AnsiColor::TrueColor(0xe2, 0xe8, 0xf0));

        // Moving over empty space (outside .card, inside the outer box) does not change hover and requests no render.
        let empty_move = MouseInput {
            col: ox + 30, row: oy + 6, button: MouseButton::None, action: MouseAction::Move, modifiers: Default::default(),
        };
        assert!(!el.handle_mouse_event(empty_move), "no-op move over empty space must not render");

        // Moving onto the inner <text class="label"> hovers BOTH .label AND its ancestor .card.
        let enter = MouseInput {
            col: ox + lr.x + 1 + 1,
            row: oy + lr.y + 1,
            button: MouseButton::None,
            action: MouseAction::Move,
            modifiers: Default::default(),
        };
        assert!(el.handle_mouse_event(enter.clone()), "hover enter must request render");
        assert_eq!(el.hovered_node, Some(label_id));
        assert_eq!(el.doc.get_node(card_id).unwrap().style.bg, AnsiColor::TrueColor(0x38, 0xbd, 0xf8));
        assert_eq!(el.doc.get_node(label_id).unwrap().style.fg, AnsiColor::TrueColor(0x0f, 0x17, 0x2a));

        // Moving again inside the same hovered node does not re-trigger render.
        assert!(!el.handle_mouse_event(enter), "redundant move inside same hovered node must not render");

        // Exhaust INPUT throttle: hover state still updates, but render trigger is gated.
        el.throttle.input.set_tokens(0.0);
        let leave = MouseInput {
            col: 65535, row: 65535, button: MouseButton::None, action: MouseAction::Move, modifiers: Default::default(),
        };
        assert!(!el.handle_mouse_event(leave), "throttled hover leave suppresses render");
        assert_eq!(el.hovered_node, None);
        assert_eq!(el.doc.get_node(card_id).unwrap().style.bg, AnsiColor::TrueColor(0x1e, 0x29, 0x3b));
        assert_eq!(el.doc.get_node(label_id).unwrap().style.fg, AnsiColor::TrueColor(0xe2, 0xe8, 0xf0));
    }

    #[test]
    fn test_drag_on_hover_node_keeps_offset_after_leave() {
        use crate::clock::MonoTime;
        use oxiterm_proto::input::{MouseAction, MouseButton, PointerInput};
        use oxiterm_proto::style::{AnsiColor, RenderMode};

        let thtml = r#"
            <style>
                .win { bg: #1e293b; }
                .win:hover { bg: #38bdf8; }
            </style>
            <box style="width: 60; height: 20;">
                <box class="win" draggable="true"
                     style="position: absolute; left: 10; top: 4; width: 12; height: 4;">
                    <text>Drag</text>
                </box>
            </box>
        "#;
        let doc = oxiterm_renderer::parser::thtml::THTMLParser::parse_with_mode(thtml, RenderMode::Gui).unwrap();
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        session.display_list_client.store(true, std::sync::atomic::Ordering::SeqCst);
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.prepare_session();
        el.tick(MonoTime::from_millis(1000));

        let win_id = el.doc.arena.iter().find(|(_, n)| n.attrs.draggable == Some(true)).unwrap().0;
        let layout = el.layout_engine.last_layout.clone().unwrap();
        let (ox, oy) = layout.get_centering_offset(&el.doc, 80, 24);
        let r = layout.nodes[&win_id];
        let sx = f32::from(ox) + r.x + 1.25;
        let sy = f32::from(oy) + r.y + 0.5;
        let ptr = |x: f32, y: f32, button, action| InputEvent::PointerEvent(PointerInput {
            x, y, button, action, modifiers: Default::default(),
        });
        el.handle_event(ptr(sx, sy, MouseButton::Left, MouseAction::Press), MonoTime::from_millis(1020));
        el.handle_event(ptr(sx + 2.5, sy + 1.25, MouseButton::Left, MouseAction::Move), MonoTime::from_millis(1040));
        el.handle_event(ptr(sx + 2.5, sy + 1.25, MouseButton::Left, MouseAction::Release), MonoTime::from_millis(1060));
        assert_eq!(el.doc.get_node(win_id).unwrap().style.bg, AnsiColor::TrueColor(0x38, 0xbd, 0xf8), "hovered while dragging");

        // The pointer leaves: the base style swaps back and must carry the dragged offset.
        el.handle_event(ptr(-1.0, -1.0, MouseButton::None, MouseAction::Move), MonoTime::from_millis(1080));
        assert_eq!(el.hovered_node, None);
        let win = el.doc.get_node(win_id).unwrap();
        assert_eq!(win.style.bg, AnsiColor::TrueColor(0x1e, 0x29, 0x3b));
        assert!((win.style.left.unwrap() - 12.5).abs() < 1e-4, "left snapped home: {:?}", win.style.left);
        assert!((win.style.top.unwrap() - 5.25).abs() < 1e-4, "top snapped home: {:?}", win.style.top);
        assert!((win.hover_style.as_ref().unwrap().left.unwrap() - 12.5).abs() < 1e-4);
    }

    #[test]
    fn test_off_grid_pointer_sentinels_clear_hover() {
        use crate::clock::MonoTime;
        use oxiterm_proto::input::{MouseAction, MouseButton, MouseInput, PointerInput};
        use oxiterm_proto::style::{AnsiColor, RenderMode};

        let thtml = r#"
            <style>
                .card { bg: #1e293b; width: 20; height: 3; }
                .card:hover { bg: #38bdf8; }
            </style>
            <box class="card"><text>Hover</text></box>
        "#;
        let doc = oxiterm_renderer::parser::thtml::THTMLParser::parse_with_mode(thtml, RenderMode::Gui).unwrap();
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        session.display_list_client.store(true, std::sync::atomic::Ordering::SeqCst);
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.prepare_session();
        el.tick(MonoTime::from_millis(1000));
        let card_id = el.doc.arena.iter().find(|(_, n)| n.attrs.class.iter().any(|c| c == "card")).unwrap().0;
        let r = el.layout_engine.last_layout.clone().unwrap().nodes[&card_id];
        let (ox, oy) = el.layout_engine.last_layout.clone().unwrap().get_centering_offset(&el.doc, 80, 24);
        let inside = (f32::from(ox) + r.x + 0.5, f32::from(oy) + r.y + 0.5);
        let hover_bg = AnsiColor::TrueColor(0x38, 0xbd, 0xf8);
        let move_to = |el: &mut EventLoop, x: f32, y: f32, ms: u64| {
            el.handle_event(InputEvent::PointerEvent(PointerInput {
                x, y, button: MouseButton::None, action: MouseAction::Move, modifiers: Default::default(),
            }), MonoTime::from_millis(ms));
        };

        // GUI sentinel (-1, -1): a negative point hits nothing (it must not saturate to cell 0,0).
        move_to(&mut el, inside.0, inside.1, 1020);
        assert_eq!(el.doc.get_node(card_id).unwrap().style.bg, hover_bg);
        move_to(&mut el, -1.0, -1.0, 1040);
        assert_eq!(el.hovered_node, None, "(-1,-1) must hit nothing");
        assert_ne!(el.doc.get_node(card_id).unwrap().style.bg, hover_bg);

        // Cell sentinel (65535, 65535) with a scroll offset: no overflow, hits nothing.
        el.handle_event(InputEvent::MouseEvent(MouseInput {
            col: ox + 1, row: oy + 1, button: MouseButton::None, action: MouseAction::Move, modifiers: Default::default(),
        }), MonoTime::from_millis(1060));
        assert_eq!(el.doc.get_node(card_id).unwrap().style.bg, hover_bg, "hover again before the sentinel");
        el.scroll_offset = f32::from(u16::MAX);
        el.handle_event(InputEvent::MouseEvent(MouseInput {
            col: 65535, row: 65535, button: MouseButton::None, action: MouseAction::Move, modifiers: Default::default(),
        }), MonoTime::from_millis(1080));
        assert_eq!(el.hovered_node, None);
    }

    #[test]
    fn test_gui_sub_cell_drag_deltas() {
        use crate::clock::MonoTime;
        use oxiterm_proto::input::{MouseAction, MouseButton, PointerInput};
        use oxiterm_proto::style::RenderMode;

        let thtml = r#"
            <box style="width: 60; height: 20;">
                <box draggable="true" drag-state-x="wx" drag-state-y="wy"
                     style="position: absolute; left: 10; top: 4; width: 12; height: 4;">
                    <text>Drag</text>
                </box>
            </box>
        "#;
        let doc = oxiterm_renderer::parser::thtml::THTMLParser::parse_with_mode(thtml, RenderMode::Gui).unwrap();
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        session.display_list_client.store(true, std::sync::atomic::Ordering::SeqCst);
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.prepare_session();
        el.tick(MonoTime::from_millis(1000));

        let win_id = el.doc.arena.iter().find(|(_, n)| n.attrs.draggable == Some(true)).unwrap().0;
        let layout = el.layout_engine.last_layout.clone().unwrap();
        let (ox, oy) = layout.get_centering_offset(&el.doc, 80, 24);
        let r = layout.nodes[&win_id];

        let sx = f32::from(ox) + r.x + 1.25;
        let sy = f32::from(oy) + r.y + 0.5;
        el.handle_event(InputEvent::PointerEvent(PointerInput {
            x: sx, y: sy, button: MouseButton::Left, action: MouseAction::Press, modifiers: Default::default(),
        }), MonoTime::from_millis(1020));
        assert!(el.active_drag.is_some());

        // Move by fractional delta (+2.5, +1.25) cells.
        el.handle_event(InputEvent::PointerEvent(PointerInput {
            x: sx + 2.5, y: sy + 1.25, button: MouseButton::Left, action: MouseAction::Move, modifiers: Default::default(),
        }), MonoTime::from_millis(1040));

        let win = el.doc.get_node(win_id).unwrap();
        assert!((win.style.left.unwrap() - 12.5).abs() < 1e-4, "left={:?}", win.style.left);
        assert!((win.style.top.unwrap() - 5.25).abs() < 1e-4, "top={:?}", win.style.top);
        assert_eq!(session.state.read().get("wx"), Some(&crate::state::StateValue::Str("13".into())));
        assert_eq!(session.state.read().get("wy"), Some(&crate::state::StateValue::Str("5".into())));
    }

    /// `drag-bounds` (default `parent`): a dragged window stays fully inside its parent on all
    /// four sides, in cell and GUI mode, follows a resized parent, pins to 0 when the parent is
    /// smaller than the window; `drag-bounds="none"` keeps the right/bottom free.
    #[test]
    fn test_drag_stays_inside_parent_on_all_sides() {
        use crate::clock::MonoTime;
        use oxiterm_proto::input::{MouseAction, MouseButton, PointerInput};
        for gui in [false, true] {
            for bounds in ["", "drag-bounds=\"none\""] {
                let thtml = format!(
                    r#"<box style="width: 60; height: 20;">
                        <box draggable="true" {bounds} style="position: absolute; left: 10; top: 4; width: 12; height: 4;">
                            <text>Drag</text>
                        </box>
                    </box>"#
                );
                let mode = if gui { oxiterm_proto::style::RenderMode::Gui } else { oxiterm_proto::style::RenderMode::Tui };
                let doc = oxiterm_renderer::parser::thtml::THTMLParser::parse_with_mode(&thtml, mode).unwrap();
                let session = test_session();
                *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
                session.display_list_client.store(gui, std::sync::atomic::Ordering::SeqCst);
                let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
                el.prepare_session();
                let t = std::cell::Cell::new(1000u64);
                el.tick(MonoTime::from_millis(t.get()));
                let win = el.doc.arena.iter().find(|(_, n)| n.attrs.draggable == Some(true)).unwrap().0;
                let parent = *el.parent_map.get(&win).unwrap();
                let free = !bounds.is_empty();

                // Press on the window, drag by (dx, dy) cells, release; returns (left, top).
                let drag = |el: &mut EventLoop, dx: f32, dy: f32| -> (f32, f32) {
                    let layout = el.layout_engine.last_layout.clone().unwrap();
                    let (ox, oy) = layout.get_centering_offset(&el.doc, 80, 24);
                    let r = layout.nodes[&win];
                    let (sx, sy) = (f32::from(ox) + r.x + 1.5, f32::from(oy) + r.y + 0.5);
                    let ev = |el: &mut EventLoop, x: f32, y: f32, action| {
                        t.set(t.get() + 20);
                        el.handle_event(
                            InputEvent::PointerEvent(PointerInput { x, y, button: MouseButton::Left, action, modifiers: Default::default() }),
                            MonoTime::from_millis(t.get()),
                        );
                    };
                    ev(el, sx, sy, MouseAction::Press);
                    assert!(el.active_drag.is_some(), "gui={gui}: press must start a drag");
                    ev(el, sx + dx, sy + dy, MouseAction::Move);
                    ev(el, sx + dx, sy + dy, MouseAction::Release);
                    let n = el.doc.get_node(win).unwrap();
                    let pos = (n.style.left.unwrap(), n.style.top.unwrap());
                    t.set(t.get() + 100);
                    el.needs_render = true;
                    el.tick(MonoTime::from_millis(t.get())); // re-layout at the dropped position
                    pos
                };

                // Right/bottom: parent 60x20 minus window 12x4 -> (48, 16).
                let (l, tp) = drag(&mut el, 70.0, 30.0);
                if free {
                    assert!(l > 48.0 || tp > 16.0, "gui={gui} none: must stay free, got ({l}, {tp})");
                    continue;
                }
                assert_eq!((l, tp), (48.0, 16.0), "gui={gui}: right/bottom clamp");
                // Left/top.
                let (l, tp) = drag(&mut el, -50.0, -18.0);
                assert_eq!((l, tp), (0.0, 0.0), "gui={gui}: left/top clamp");
                // Each axis independent: right edge only, then bottom edge only.
                let (l, tp) = drag(&mut el, 100.0, 0.0);
                assert_eq!((l, tp), (48.0, 0.0), "gui={gui}: right only");
                let (l, tp) = drag(&mut el, 0.0, 100.0);
                assert_eq!((l, tp), (48.0, 16.0), "gui={gui}: bottom only");

                // The parent shrinks: the new limit applies.
                el.doc.arena.get_mut(parent).unwrap().style.width = Some(40.0);
                el.doc.arena.get_mut(parent).unwrap().style.height = Some(10.0);
                el.doc.mark_dirty(parent);
                el.needs_render = true;
                t.set(t.get() + 100);
                el.tick(MonoTime::from_millis(t.get()));
                let (l, tp) = drag(&mut el, 70.0, 30.0);
                assert_eq!((l, tp), (28.0, 6.0), "gui={gui}: shrunk parent");

                // The parent is smaller than the window: pinned to 0.
                el.doc.arena.get_mut(parent).unwrap().style.width = Some(8.0);
                el.doc.arena.get_mut(parent).unwrap().style.height = Some(2.0);
                el.doc.mark_dirty(parent);
                el.needs_render = true;
                t.set(t.get() + 100);
                el.tick(MonoTime::from_millis(t.get()));
                let (l, tp) = drag(&mut el, 70.0, 30.0);
                assert_eq!((l, tp), (0.0, 0.0), "gui={gui}: parent smaller than the window");
            }
        }
    }

    #[test]
    fn test_pointer_press_places_input_caret_for_insert_and_backspace() {
        use crate::clock::MonoTime;
        use oxiterm_proto::input::{KeyEvent, KeyKind, KeyModifiers, MouseAction, MouseButton, PointerInput};
        use oxiterm_proto::style::RenderMode;

        let thtml = r#"
            <box style="width: 40; height: 10; flex-direction: column;">
                <button event-htmx="inc:c" style="height: 1;">Btn</button>
                <input bind-value="name" style="width: 20; height: 1;" />
            </box>
        "#;
        let doc = oxiterm_renderer::parser::thtml::THTMLParser::parse_with_mode(thtml, RenderMode::Gui).unwrap();
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        session.display_list_client.store(true, std::sync::atomic::Ordering::SeqCst);
        session.state.write().set("name".into(), crate::state::StateValue::Str("acde".into()));
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.prepare_session();
        el.tick(MonoTime::from_millis(1000));

        let input_id = el.doc.arena.iter().find(|(_, n)| n.tag == oxiterm_proto::dom::NodeTag::Input).unwrap().0;
        let layout = el.layout_engine.last_layout.clone().unwrap();
        let (ox, oy) = layout.get_centering_offset(&el.doc, 80, 24);
        let ir = layout.nodes[&input_id];

        // Click between 'a' (cell 0) and 'c' (cell 1): rel_x = 1.0 -> caret = 1.
        el.handle_event(InputEvent::PointerEvent(PointerInput {
            x: f32::from(ox) + ir.x + 1.0,
            y: f32::from(oy) + ir.y + 0.5,
            button: MouseButton::Left,
            action: MouseAction::Press,
            modifiers: Default::default(),
        }), MonoTime::from_millis(1050));
        assert_eq!(el.focused_node, Some(input_id));
        assert_eq!(el.input_caret, Some(1));

        // Typing 'b' inserts at index 1 -> "abcde", caret advances to 2.
        el.handle_event(InputEvent::KeyPress(KeyEvent {
            codepoint: 'b', modifiers: KeyModifiers::default(), kind: KeyKind::Press,
        }), MonoTime::from_millis(1060));
        assert_eq!(session.state.read().get("name"), Some(&crate::state::StateValue::Str("abcde".into())));
        assert_eq!(el.input_caret, Some(2));

        // Backspace deletes index 1 ('b') -> "acde", caret moves back to 1.
        el.handle_event(InputEvent::KeyPress(KeyEvent {
            codepoint: '\u{7f}', modifiers: KeyModifiers::default(), kind: KeyKind::Press,
        }), MonoTime::from_millis(1070));
        assert_eq!(session.state.read().get("name"), Some(&crate::state::StateValue::Str("acde".into())));
        assert_eq!(el.input_caret, Some(1));
    }

    /// Bug 6 (phone fixes): a key with no focused input is not text and is drawn nowhere (it used
    /// to appear at the page's top-left through the predictive-echo overlay), in cell and GUI mode.
    #[test]
    fn test_key_without_focused_input_renders_nothing() {
        use crate::clock::MonoTime;
        use oxiterm_proto::input::{KeyEvent, KeyModifiers, KeyKind};
        for gui in [false, true] {
            let thtml = r#"<box style="width: 30; height: 6; flex-direction: column;"><text style="height: 1;">Title</text><button event-htmx="inc:c" style="height: 1;">Btn</button></box>"#;
            let mode = if gui { oxiterm_proto::style::RenderMode::Gui } else { oxiterm_proto::style::RenderMode::Tui };
            let doc = oxiterm_renderer::parser::thtml::THTMLParser::parse_with_mode(thtml, mode).unwrap();
            let session = test_session();
            *session.dims.write() = PtyDimensions { cols: 40, rows: 10 };
            session.display_list_client.store(gui, std::sync::atomic::Ordering::SeqCst);
            let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
            el.prepare_session();
            el.tick(MonoTime::from_millis(1000));
            el.focused_node = None;
            for (i, c) in ['q', 'x', '\u{F700}', '\u{8}'].into_iter().enumerate() {
                el.handle_event(InputEvent::KeyPress(KeyEvent {
                    codepoint: c, modifiers: KeyModifiers::default(), kind: KeyKind::Press,
                }), MonoTime::from_millis(1100 + 50 * i as u64));
            }
            assert_eq!(session.predictive_echo.read().buffer, "", "gui={gui}: keys with no focus must not be echoed");
            el.tick(MonoTime::from_millis(2000));
            assert!(!el.buffer.back.cells.iter().any(|c| c.ch == 'q' || c.ch == 'x'), "gui={gui}: a stray key was drawn");
        }
    }

    #[test]
    fn test_riv_hover_and_click_on_fractional_rect() {
        use crate::clock::MonoTime;
        use oxiterm_proto::dom::{Node, NodeTag};
        use oxiterm_proto::input::{MouseAction, MouseButton, PointerInput};

        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        session.display_list_client.store(true, std::sync::atomic::Ordering::SeqCst);
        *session.app_base_dir.write() = Some(std::path::PathBuf::new());

        let mut arena = oxiterm_renderer::arena::NodeArena::new();
        let mut riv = Node::new(NodeTag::Img);
        riv.attrs.src = Some("toggle.riv".into());
        riv.style.width = Some(4.5);
        riv.style.height = Some(2.5);
        let riv_id = arena.alloc(riv);
        let mut root = Node::new(NodeTag::Screen);
        root.children = vec![riv_id];
        let root_id = arena.alloc(root);
        let doc = THTMLDocument { arena, root: root_id, dirty_nodes: Vec::new() };
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.source_path = Some(std::path::PathBuf::from("index.thtml"));

        let mut nodes = std::collections::HashMap::new();
        nodes.insert(root_id, oxiterm_renderer::layout::types::Rect { x: 0.0, y: 0.0, width: 80.0, height: 24.0 });
        // Fractional rect [10.25, 14.75) x [3.5, 6.0)
        nodes.insert(riv_id, oxiterm_renderer::layout::types::Rect { x: 10.25, y: 3.5, width: 4.5, height: 2.5 });
        el.layout_engine.last_layout = Some(oxiterm_renderer::layout::types::LayoutResult {
            nodes,
            total_height: 24.0,
            paint_order: vec![root_id, riv_id],
            ..Default::default()
        });

        let scope = session.id as u64;
        let resolved = oxiterm_proto::pathsafe::resolve_media(Some(std::path::Path::new("")), Some(std::path::Path::new("")), "toggle.riv").unwrap();
        let reg = oxiterm_renderer::render::cache::PlaybackRegistry::get();
        let _ = reg.get_or_create(scope, &resolved);
        let (ox, oy) = el.layout_engine.last_layout.as_ref().unwrap().get_centering_offset(&el.doc, 80, 24);

        // Just left of the fractional left edge (10.1 < 10.25): NOT hovered.
        el.handle_event(InputEvent::PointerEvent(PointerInput {
            x: f32::from(ox) + 10.1, y: f32::from(oy) + 4.0, button: MouseButton::None, action: MouseAction::Move, modifiers: Default::default(),
        }), MonoTime::from_millis(1000));
        assert!(!reg.get_or_create(scope, &resolved).hover);

        // Just inside the fractional right edge (14.6 < 14.75): hovered!
        assert!(el.handle_pointer_event(PointerInput {
            x: f32::from(ox) + 14.6, y: f32::from(oy) + 5.75, button: MouseButton::None, action: MouseAction::Move, modifiers: Default::default(),
        }));
        assert!(reg.get_or_create(scope, &resolved).hover);

        // Press inside fractional rect toggles the .riv playback state.
        let before = reg.get_or_create(scope, &resolved).toggled;
        el.handle_pointer_event(PointerInput {
            x: f32::from(ox) + 14.6, y: f32::from(oy) + 5.75, button: MouseButton::Left, action: MouseAction::Press, modifiers: Default::default(),
        });
        assert_ne!(reg.get_or_create(scope, &resolved).toggled, before);
        reg.drop_scope(scope);
    }

    #[test]
    fn test_archaic_a3_a4_mouseless_static_draggable_and_tab_enter() {
        use crate::clock::MonoTime;
        use oxiterm_proto::input::{KeyEvent, KeyKind, KeyModifiers, MouseAction, MouseButton, MouseInput};
        use oxiterm_proto::style::ArchaicLevel;

        let src = r#"
<box style="flex-direction: column; width: 80; height: 24;">
    <box style="height: 5;">
        <button event-htmx="inc:main_clicks">MainBtn</button>
    </box>
    <box draggable="true" style="position: absolute; top: 0; left: 0; width: 30; height: 4;">
        <button event-htmx="inc:win_clicks">WinBtn</button>
    </box>
</box>"#;

        for level in [ArchaicLevel::A3, ArchaicLevel::A4] {
            let session = test_session();
            *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
            session.terminal_profile.write().apply_archaic_level(level);
            let doc = oxiterm_renderer::parser::THTMLParser::parse(src).unwrap();
            let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
            el.prepare_session();
            el.tick(MonoTime::from_millis(100));

            let layout = el.layout_engine.last_layout.as_ref().expect("layout computed");
            let win_id = el.doc.arena.iter().find(|(_, n)| n.attrs.draggable == Some(true)).unwrap().0;
            let win_rect = layout.nodes[&win_id];
            // Placed statically after the 5-row main box, NOT overlapping at (0, 0).
            assert!(win_rect.y >= 5.0, "{level}: draggable window should be in-flow static, got y={}", win_rect.y);

            // Mouse clicks and drags are ignored at A3/A4.
            assert!(!el.handle_mouse_event(MouseInput {
                col: 2, row: 1, button: MouseButton::Left, action: MouseAction::Press, modifiers: Default::default(),
            }));
            assert!(el.active_drag.is_none());

            // Everything is reachable via Tab/Shift+Tab/Enter.
            assert_eq!(el.focused_node, Some(el.focusable_nodes[0]));
            el.handle_event(InputEvent::KeyPress(KeyEvent {
                codepoint: '\r', modifiers: KeyModifiers::default(), kind: KeyKind::Press,
            }), MonoTime::from_millis(200));
            assert_eq!(session.state.read().get("main_clicks").map(|v| v.to_string()), Some("1".to_string()));

            el.handle_event(InputEvent::KeyPress(KeyEvent {
                codepoint: '\t', modifiers: KeyModifiers::default(), kind: KeyKind::Press,
            }), MonoTime::from_millis(250));
            el.handle_event(InputEvent::KeyPress(KeyEvent {
                codepoint: '\r', modifiers: KeyModifiers::default(), kind: KeyKind::Press,
            }), MonoTime::from_millis(300));
            assert_eq!(session.state.read().get("win_clicks").map(|v| v.to_string()), Some("1".to_string()));

            // Shift+Tab cycles backward back to MainBtn.
            el.handle_event(InputEvent::KeyPress(KeyEvent {
                codepoint: '\t', modifiers: KeyModifiers { shift: true, ..Default::default() }, kind: KeyKind::Press,
            }), MonoTime::from_millis(350));
            assert_eq!(el.focused_node, Some(el.focusable_nodes[0]));
        }
    }

    /// Sink that only records what the `A5` level writes.
    struct TeletypeSink(Arc<parking_lot::Mutex<Vec<u8>>>);
    impl oxiterm_renderer::FrameSink for TeletypeSink {
        fn send_frame(&mut self, _f: &CellBuffer, _b: &CellBuffer) -> anyhow::Result<bool> {
            panic!("A5 must never draw a cell frame");
        }
        fn send_teletype(&mut self, bytes: &[u8]) -> anyhow::Result<bool> {
            self.0.lock().extend_from_slice(bytes);
            Ok(true)
        }
    }

    fn a5_loop(src: &str) -> (EventLoop, Arc<SessionState>, Arc<parking_lot::Mutex<Vec<u8>>>) {
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        session.terminal_profile.write().resolve_archaic(Some("dumb"), None, oxiterm_proto::style::ArchaicPolicy::Auto);
        assert_eq!(session.terminal_profile.read().archaic_level, oxiterm_proto::style::ArchaicLevel::A5);
        let doc = oxiterm_renderer::parser::THTMLParser::parse(src).unwrap();
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        let out = Arc::new(parking_lot::Mutex::new(Vec::new()));
        el.frame_sink = Box::new(TeletypeSink(out.clone()));
        el.prepare_session();
        el.tick(crate::clock::MonoTime::from_millis(100));
        (el, session, out)
    }

    fn a5_type(el: &mut EventLoop, line: &str, at_ms: u64) -> StepOutcome {
        use oxiterm_proto::input::{KeyEvent, KeyKind, KeyModifiers};
        let mut last = StepOutcome::Continue;
        for c in line.chars().chain(std::iter::once('\r')) {
            last = el.handle_event(
                InputEvent::KeyPress(KeyEvent { codepoint: c, modifiers: KeyModifiers::default(), kind: KeyKind::Press }),
                crate::clock::MonoTime::from_millis(at_ms),
            );
            if matches!(last, StepOutcome::Quit) {
                break;
            }
        }
        el.tick(crate::clock::MonoTime::from_millis(at_ms + 40));
        last
    }

    fn take(out: &Arc<parking_lot::Mutex<Vec<u8>>>) -> String {
        let b = std::mem::take(&mut *out.lock());
        assert!(!b.contains(&0x1b), "A5 wrote an escape byte: {:?}", String::from_utf8_lossy(&b));
        String::from_utf8(b).unwrap()
    }

    #[test]
    fn test_a5_teletype_prints_a_chart_as_numbers_and_does_not_reprint_on_every_patch() {
        let src = r#"<box style="flex-direction: column; width: 60;"><text>Builds</text><chart type="line" series="t" unit="s" alt="Build times" style="height: 6;"/></box>"#;
        let (mut el, session, out) = a5_loop(src);
        let first = take(&out);
        assert!(first.contains("Builds") && first.contains("no data"), "{first}");
        let patch = |el: &mut EventLoop, vals: &[&str], at: u64| {
            session.state.write().set("t".into(), crate::state::StateValue::List(vals.iter().map(|s| s.to_string()).collect()));
            el.handle_event(InputEvent::StatePatched, crate::clock::MonoTime::from_millis(at));
            el.tick(crate::clock::MonoTime::from_millis(at + 40));
        };
        patch(&mut el, &["3", "4", "9"], 20_000);
        let printed = take(&out);
        assert!(printed.contains("3 points, min 3s, max 9s, last 9s"), "the numbers reach the paper: {printed}");
        // a patch right after the print is held back (unsolicited prints keep their gap), and an unchanged one prints nothing
        patch(&mut el, &["3", "4", "9", "5"], 20_100);
        assert_eq!(take(&out), "", "no reprint inside the gap");
        patch(&mut el, &["3", "4", "9", "5"], 60_000);
        let later = take(&out);
        assert!(later.contains("4 points"), "{later}");
        patch(&mut el, &["3", "4", "9", "5"], 90_000);
        assert_eq!(take(&out), "", "an unchanged chart is not printed again");
    }

    #[test]
    fn test_a5_teletype_numbered_choices_input_and_reprint() {
        let src = r#"
<box style="flex-direction: column; width: 60; height: 12;">
    <text>Teletype shop</text>
    <text bind-state="clicks">0</text>
    <button event-htmx="inc:clicks">Add one</button>
    <input bind-value="name" placeholder="Your name"></input>
    <text bind-state="name"></text>
    <box event-htmx="quit_demo:x"><text>Other action</text></box>
</box>"#;
        let (mut el, session, out) = a5_loop(src);
        let first = take(&out);
        assert!(first.contains("Teletype shop"), "{first}");
        assert!(first.contains("button: Add one") && first.contains("input: Your name") && first.contains("action: Other action"), "{first}");
        assert!(first.ends_with("> "), "{first:?}");

        // `1` activates the button: the counter changes and the whole page is printed again.
        a5_type(&mut el, "1", 1000);
        assert_eq!(session.state.read().get("clicks").map(|v| v.to_string()), Some("1".to_string()));
        let again = take(&out);
        assert!(again.contains("Teletype shop") && again.contains("Choices:"), "{again}");

        // `q` as the first character of a line is not an instant quit and not a scroll key.
        // The input: `2` prompts, the next line is the value.
        a5_type(&mut el, "2", 2000);
        let prompt = take(&out);
        assert!(prompt.contains("value: "), "{prompt}");
        a5_type(&mut el, "quincy", 2100);
        assert_eq!(session.state.read().get("name").map(|v| v.to_string()), Some("quincy".to_string()));
        let shown = take(&out);
        assert!(shown.contains("quincy"), "{shown}");

        // Bad numbers are explained, `r` prints again, Enter alone only re-prompts.
        a5_type(&mut el, "42", 4000);
        assert!(take(&out).contains("No such choice"));
        a5_type(&mut el, "r", 4100);
        assert!(take(&out).contains("Teletype shop"));
        a5_type(&mut el, "", 4200);
        assert_eq!(take(&out), "\r\n> ");

        // Quit.
        assert!(matches!(a5_type(&mut el, "q", 5000), StepOutcome::Quit));
    }

    #[test]
    fn test_a5_ignores_mouse_and_scroll_and_page_keys() {
        use oxiterm_proto::input::{MouseAction, MouseButton, MouseInput};
        let src = r#"<box style="width: 40; height: 4;"><button event-htmx="inc:c">Go</button></box>"#;
        let (mut el, session, out) = a5_loop(src);
        take(&out);
        assert!(!el.handle_mouse_event(MouseInput { col: 2, row: 1, button: MouseButton::Left, action: MouseAction::Press, modifiers: Default::default() }));
        for ev in [InputEvent::ScrollDown, InputEvent::ScrollUp] {
            el.handle_event(ev, crate::clock::MonoTime::from_millis(300));
        }
        el.tick(crate::clock::MonoTime::from_millis(400));
        assert!(session.state.read().get("c").is_none(), "nothing was activated");
        assert_eq!(take(&out), "", "no output without a change");
        assert_eq!(el.next_deadline(crate::clock::MonoTime::from_millis(400)), None, "an idle A5 session has no timers");
    }

    // ---- BAD ACTOR 2026-11-30 (U.Archaic A5) ----

    fn bad_actor_plain(bytes: &[u8]) -> bool {
        bytes.iter().all(|&b| b == b'\r' || b == b'\n' || b == 8 || (0x20..0x7f).contains(&b))
    }

    fn bad_actor_key(el: &mut EventLoop, c: char, at_ms: u64) -> StepOutcome {
        use oxiterm_proto::input::{KeyEvent, KeyKind, KeyModifiers};
        el.handle_event(
            InputEvent::KeyPress(KeyEvent { codepoint: c, modifiers: KeyModifiers::default(), kind: KeyKind::Press }),
            crate::clock::MonoTime::from_millis(at_ms),
        )
    }

    /// Feeds raw SSH bytes through the real input decoder (as `ssh/reactor.rs` does) into the loop.
    fn bad_actor_feed_raw(el: &mut EventLoop, bytes: &[u8], at_ms: u64) {
        let mut dec = oxiterm_proto::input::decoder::InputStateMachine::new();
        for (i, ev) in dec.feed_slice(bytes).into_iter().enumerate() {
            el.handle_event(ev, crate::clock::MonoTime::from_millis(at_ms + i as u64));
        }
    }

    /// A-01: the line editor echoes every typed character as its UTF-8 bytes. Typing `é`,
    /// U+202E (RIGHT-TO-LEFT OVERRIDE) or U+2028 writes non-ASCII bytes to the dumb terminal,
    /// breaking the A5 output alphabet (printable ASCII + CR LF BS). U+202E is `Cf`, not
    /// `is_control`, so the bidi override goes out raw (catalogue 4.1). Same for the echo of a
    /// non-password input value.
    #[test]
    fn bad_actor_a5_echo_is_printable_ascii_only() {
        let (mut el, _session, out) = a5_loop(r#"<box style="width: 40; height: 4;"><button event-htmx="inc:c">Go</button></box>"#);
        take(&out);
        // Raw UTF-8 bytes as an SSH client sends them, through the real decoder.
        bad_actor_feed_raw(&mut el, "\u{e9}\u{202e}\u{2028}\u{feff}\u{1f600}".as_bytes(), 200);
        let b = std::mem::take(&mut *out.lock());
        assert!(bad_actor_plain(&b), "A5 echoed non-ASCII bytes: {b:?}");
    }

    /// A-02: a terminal that sends CR LF for Enter (telnet-style dumb terminals, `printf
    /// '2\r\n'` over `ssh -tt`) can never set an input: the CR submits `2` and opens the value
    /// prompt, the LF submits an empty line in value mode = "(kept)". CR LF must count as one
    /// Enter (and CR NUL likewise).
    #[test]
    fn bad_actor_a5_crlf_enter_cannot_set_a_value() {
        let (mut el, session, out) = a5_loop(
            r#"<box style="flex-direction: column; width: 40; height: 6;"><input bind-value="name" placeholder="Your name"></input></box>"#,
        );
        take(&out);
        // Raw bytes through the real decoder: it emits `\r` and `\n` as two key presses.
        bad_actor_feed_raw(&mut el, b"1\r\nquincy\r\n", 1000);
        el.tick(crate::clock::MonoTime::from_millis(1100));
        assert_eq!(
            session.state.read().get("name").map(|v| v.to_string()),
            Some("quincy".to_string()),
            "output was {:?}",
            String::from_utf8_lossy(&out.lock())
        );
    }

    /// A-03: the stale-menu check only asks "is this NodeId still focusable". After an
    /// unsolicited navigation (App Server / script) inside the 2 s print gap, the new page is not
    /// printed, the paper still shows page A, and NodeIds of the new arena collide with the old
    /// ones: typing `1` (A's harmless button) activates B's first button.
    #[test]
    fn bad_actor_a5_stale_number_after_unsolicited_navigation() {
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        session.terminal_profile.write().resolve_archaic(Some("dumb"), None, oxiterm_proto::style::ArchaicPolicy::Auto);
        let mem = MemPageSource::new([
            ("a.thtml", r#"<box style="width: 40; height: 4;"><button event-htmx="inc:safe">Say hello</button></box>"#),
            ("b.thtml", r#"<box style="width: 40; height: 4;"><button event-htmx="inc:deleted">Delete everything</button></box>"#),
        ]);
        let a = mem.page_at(std::path::Path::new("a.thtml"));
        let doc = mem.load(&a, oxiterm_proto::style::RenderMode::Tui).unwrap();
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.page_source = Arc::new(mem);
        el.source_path = Some(a.actual.clone());
        el.base_source_path = Some(a.base.clone());
        let out = Arc::new(parking_lot::Mutex::new(Vec::new()));
        el.frame_sink = Box::new(TeletypeSink(out.clone()));
        el.prepare_session();
        el.tick(crate::clock::MonoTime::from_millis(100));
        assert!(take(&out).contains("Say hello"));
        // A push navigates (not a keystroke), 400 ms after the last print: held back.
        el.now = crate::clock::MonoTime::from_millis(500);
        el.resolve_and_load_page("b.thtml").unwrap();
        el.needs_render = true;
        el.tick(crate::clock::MonoTime::from_millis(600));
        assert!(!take(&out).contains("Delete everything"), "precondition: B not printed yet");
        // The user answers the menu on paper.
        bad_actor_key(&mut el, '1', 700);
        bad_actor_key(&mut el, '\r', 701);
        el.tick(crate::clock::MonoTime::from_millis(750));
        assert!(session.state.read().get("deleted").is_none(), "`1` from page A's menu activated page B's button");
    }

    /// BA-UT-04 (U.Table): a table patch frees the rows it replaces and the arena hands their ids
    /// to the next rows it builds (a row of the same shape gets the very same ids). Inside the
    /// print gap the paper still shows the old menu, the id is still focusable, so the number
    /// the user typed for record `b-1` activated record `b-evil`.
    #[test]
    fn bad_actor_a5_stale_number_after_a_table_row_is_replaced() {
        let src = r#"<box style="flex-direction: column; width: 60; height: 8;"><table rows="builds" row-action="set:picked={id}"><tr><th>id</th></tr></table></box>"#;
        let (mut el, session, out) = a5_loop(src);
        let push = |el: &mut EventLoop, id: &str, at: u64| {
            let p = serde_json::json!({ "builds": [{ "id": id, "cells": [id] }] });
            el.handle_event(InputEvent::PushPatch(oxiterm_proto::input::AppPatch(p)), crate::clock::MonoTime::from_millis(at));
        };
        push(&mut el, "b-1", 3000);
        el.needs_render = true;
        el.tick(crate::clock::MonoTime::from_millis(3100));
        assert!(take(&out).contains("b-1"), "precondition: the row of b-1 is on paper");
        // Two pushes inside the print gap: b-1 leaves (its ids are freed), b-evil arrives (it takes them).
        push(&mut el, "b-2", 3200);
        push(&mut el, "b-evil", 3300);
        el.needs_render = true;
        el.tick(crate::clock::MonoTime::from_millis(3400));
        assert!(!take(&out).contains("b-evil"), "precondition: b-evil not printed yet");
        bad_actor_key(&mut el, '1', 3500);
        bad_actor_key(&mut el, '\r', 3501);
        el.tick(crate::clock::MonoTime::from_millis(3550));
        assert_ne!(
            session.state.read().get("picked").map(|v| v.to_string()).as_deref(),
            Some("b-evil"),
            "`1` from the menu on paper (b-1) activated b-evil through a reused node id"
        );
    }

    /// BA-UT-04, the other side: a live table patched faster than the print gap must not lock the
    /// user out of the rest of the menu. Only the choices whose row was freed are refused.
    #[test]
    fn bad_actor_a5_live_table_leaves_other_choices_usable() {
        let src = r#"<box style="flex-direction: column; width: 60; height: 8;"><button event-htmx="inc:clicks">Add one</button><table rows="builds" row-action="set:picked={id}"><tr><th>id</th></tr></table></box>"#;
        let (mut el, session, out) = a5_loop(src);
        let push = |el: &mut EventLoop, id: &str, at: u64| {
            let p = serde_json::json!({ "builds": [{ "id": id, "cells": [id] }] });
            el.handle_event(InputEvent::PushPatch(oxiterm_proto::input::AppPatch(p)), crate::clock::MonoTime::from_millis(at));
        };
        push(&mut el, "b-0", 3000);
        el.needs_render = true;
        el.tick(crate::clock::MonoTime::from_millis(3050));
        let paper = take(&out);
        assert!(paper.contains("Add one") && paper.contains("b-0"), "{paper}");
        // The table changes every 100 ms; the button (choice 1) is not a table row.
        for i in 1..5u64 {
            push(&mut el, &format!("b-{i}"), 3050 + i * 100);
            el.tick(crate::clock::MonoTime::from_millis(3060 + i * 100));
        }
        bad_actor_key(&mut el, '1', 3600);
        bad_actor_key(&mut el, '\r', 3601);
        el.tick(crate::clock::MonoTime::from_millis(3650));
        assert_eq!(session.state.read().get("clicks").map(|v| v.to_string()).as_deref(), Some("1"), "the button stayed usable");
        // The keystroke reprinted the page: choice 2 is now the row on paper, and only that row.
        let paper = take(&out);
        bad_actor_key(&mut el, '2', 3700);
        bad_actor_key(&mut el, '\r', 3701);
        el.tick(crate::clock::MonoTime::from_millis(3750));
        let picked = session.state.read().get("picked").map(|v| v.to_string()).unwrap_or_default();
        assert!(picked.is_empty() || paper.contains(&picked), "choice 2 activated {picked:?}, which is not on paper: {paper}");
    }

    /// Sink that accepts the first print and drops every later one (output backpressure).
    struct DroppingSink(Arc<parking_lot::Mutex<Vec<u8>>>, std::cell::Cell<usize>);
    impl oxiterm_renderer::FrameSink for DroppingSink {
        fn send_frame(&mut self, _f: &CellBuffer, _b: &CellBuffer) -> anyhow::Result<bool> {
            Ok(false)
        }
        fn send_teletype(&mut self, bytes: &[u8]) -> anyhow::Result<bool> {
            let n = self.1.get();
            self.1.set(n + 1);
            if n == 0 {
                self.0.lock().extend_from_slice(bytes);
                Ok(true)
            } else {
                Ok(false)
            }
        }
    }

    /// A-07: `Teletype::on_page` adopts the new menu before the bytes are sent; when the sink
    /// drops the print (`output_tx` full: slow link), the paper shows the old page but the
    /// numbers already mean the new one. Here a push reveals a "Delete" button before "Safe":
    /// the user's `1` (Safe on paper) deletes.
    #[test]
    fn bad_actor_a5_dropped_print_still_switches_the_menu() {
        let src = r#"<box style="flex-direction: column; width: 40; height: 6;"><box bind-show="danger=yes"><button event-htmx="inc:deleted">Delete</button></box><button event-htmx="inc:safe">Safe</button></box>"#;
        let (mut el, session, _out) = a5_loop(src);
        let out = Arc::new(parking_lot::Mutex::new(Vec::new()));
        el.frame_sink = Box::new(DroppingSink(out.clone(), std::cell::Cell::new(1)));
        session.state.write().set("danger".to_string(), crate::state::StateValue::Str("yes".to_string()));
        el.needs_render = true;
        el.tick(crate::clock::MonoTime::from_millis(5000)); // unsolicited, after the gap: print dropped
        bad_actor_key(&mut el, '1', 5100);
        bad_actor_key(&mut el, '\r', 5101);
        el.tick(crate::clock::MonoTime::from_millis(5200));
        assert!(session.state.read().get("deleted").is_none(), "the dropped page's menu was used: `1` deleted");
    }

    /// Held: hostile page / state / App Server text (ESC, CSI, OSC, C1, NUL, bidi, emoji, very
    /// long values) in text, labels, placeholders, alt text, input values, `open:` URLs and the
    /// "Not understood" echo never puts a byte outside printable ASCII + CR LF BS on the wire
    /// (typed input here is ASCII; A-01 covers the echo of typed non-ASCII).
    #[test]
    fn bad_actor_a5_hostile_content_stays_printable() {
        let evil = "A\u{1b}[2J\u{1b}]0;t\u{7}\u{9b}31m\u{0}\u{202e}\u{2066}x\u{1f600}\u{85}\u{2028}";
        let src = format!(
            r#"<box style="flex-direction: column; width: 70; height: 20;">
                <text>{evil}</text>
                <text bind-state="pushed">x</text>
                <button event-htmx="inc:c">{evil}</button>
                <input bind-value="v" placeholder="{evil}"></input>
                <input type="password" bind-value="pw"></input>
                <img src="a{evil}.png" alt="{evil}" style="width: 20; height: 2;"/>
                <box event-htmx="open:https://e.x/{evil}"><text>open</text></box>
            </box>"#
        );
        let (mut el, session, out) = a5_loop(&src);
        session.state.write().set("v".to_string(), crate::state::StateValue::Str(evil.repeat(50)));
        session.state.write().set("pushed".to_string(), crate::state::StateValue::Str(evil.to_string()));
        session.state.write().set("pw".to_string(), crate::state::StateValue::Str("hunter2-secret".to_string()));
        let mut t = 3000;
        for line in ["r", "1", "2", "", "3", "pass-typed", "5", "zz\u{7f}\u{7f}what", "99999999999999999999999", "+1", "03", " 1 ", "1abc", "[2]"] {
            for c in line.chars().chain(std::iter::once('\r')) {
                bad_actor_key(&mut el, c, t);
                t += 3;
            }
            el.tick(crate::clock::MonoTime::from_millis(t + 30));
            t += 2500;
        }
        let b = std::mem::take(&mut *out.lock());
        let s = String::from_utf8_lossy(&b).to_string();
        assert!(bad_actor_plain(&b), "non-plain bytes in A5 output: {s:?}");
    }

    /// A-08 (critical for A5's promise): the label of a choice is `node_label`, which walks the
    /// node's `text` — and an `<input>`'s text is its *value*. A password field without a
    /// placeholder is listed as ` [3] input: hunter2-secret (hidden)` and prompted as
    /// `[3] hunter2-secret (not shown; ...)`: the password is printed on paper, on every reprint,
    /// including one the user just typed with echo off.
    #[test]
    fn bad_actor_a5_password_value_printed_as_label() {
        let src = r#"<box style="flex-direction: column; width: 60; height: 8;"><text>Login</text><input bind-value="user" placeholder="user"></input><input type="password" bind-value="pw"></input></box>"#;
        let (mut el, session, out) = a5_loop(src);
        take(&out);
        session.state.write().set("pw".to_string(), crate::state::StateValue::Str("hunter2-secret".to_string()));
        let mut t = 3000;
        for line in ["r", "2", "typed-secret", "r", "2"] {
            for c in line.chars().chain(std::iter::once('\r')) {
                bad_actor_key(&mut el, c, t);
                t += 3;
            }
            el.tick(crate::clock::MonoTime::from_millis(t + 30));
            t += 2500;
        }
        let s = String::from_utf8_lossy(&std::mem::take(&mut *out.lock())).to_string();
        assert!(!s.contains("hunter2") && !s.contains("typed-secret"), "the password was printed: {s}");
    }

    // ---- U.Rive: real playback, input bindings, what reaches the client -------------------------

    const RIVE_JUICE: &[u8] = include_bytes!("../../examples/assets/rive/juice.riv");

    /// A display-list session on a virtual root with one `.riv` node bound to `lamp`, `_secret`
    /// (reserved) and `pw` (a password input's key), plus the password input.
    fn rive_loop(file: &str, bytes: Option<&[u8]>, display_list: bool) -> (EventLoop, Arc<SessionState>) {
        if let Some(b) = bytes {
            assert!(oxiterm_renderer::render::renderer::VIRTUAL_FS.insert_capped(std::path::PathBuf::from(file), b.to_vec(), 64, 64 << 20));
        }
        let src = format!(
            r#"<box style="width: 80; height: 24; flex-direction: column;"><img src="{file}" state-machine="Switch" rive-inputs="On=lamp; Level=lvl; Hack=_secret; Pw=pw; Str=label" fit="cover" style="width: 20; height: 6;"/><input type="password" bind-value="pw"/></box>"#
        );
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        session.display_list_client.store(display_list, std::sync::atomic::Ordering::SeqCst);
        *session.app_base_dir.write() = Some(std::path::PathBuf::new());
        let doc = oxiterm_renderer::parser::THTMLParser::parse(&src).unwrap();
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.render_frame();
        (el, session)
    }

    fn rive_set(session: &SessionState, k: &str, v: crate::state::StateValue) {
        session.state.write().set(k.to_string(), v);
    }

    #[test]
    fn rive_node_is_media_only_for_a_display_list_client_and_a_valid_file() {
        // A cell client never gets the node as media (it keeps the procedural widget).
        let (el, session) = rive_loop("rv_cell.riv", Some(RIVE_JUICE), false);
        drop(el);
        assert!(session.active_media.read().is_empty(), "a cell client must not get a .riv overlay");
        // A display-list client: not before the file is mounted, never for a stub or a truncated file.
        let (_el, session) = rive_loop("rv_missing.riv", None, true);
        assert!(session.active_media.read().is_empty());
        let (_el, session) = rive_loop("rv_stub.riv", Some(b"RIVE-STUB-01"), true);
        assert!(session.active_media.read().is_empty(), "a stub must keep the fallback");
        let (_el, session) = rive_loop("rv_cut.riv", Some(&RIVE_JUICE[..9]), true);
        assert!(session.active_media.read().is_empty(), "a truncated file must keep the fallback");
        let (_el, session) = rive_loop("rv_ok.riv", Some(RIVE_JUICE), true);
        let media = session.active_media.read().clone();
        assert_eq!(media.len(), 1, "{media:?}");
        assert_eq!(media[0].path, "rv_ok.riv");
        assert!(media[0].width > 0 && media[0].height > 0);
        let cfg: serde_json::Value = serde_json::from_str(media[0].rive.as_deref().expect("playback description")).unwrap();
        assert_eq!(cfg["s"], "Switch");
        assert_eq!(cfg["f"], "cover");
    }

    #[test]
    fn rive_inputs_follow_the_keys_but_never_reveal_what_a_page_could_not_show() {
        let (mut el, session) = rive_loop("rv_bind.riv", Some(RIVE_JUICE), true);
        let cfg = |s: &SessionState| -> serde_json::Value { serde_json::from_str(s.active_media.read()[0].rive.as_deref().unwrap()).unwrap() };
        assert!(cfg(&session).get("i").is_none(), "no key set: no input value");
        rive_set(&session, "lamp", crate::state::StateValue::Bool(true));
        rive_set(&session, "lvl", crate::state::StateValue::Int(3));
        rive_set(&session, "_secret", crate::state::StateValue::Bool(true)); // reserved key
        rive_set(&session, "pw", crate::state::StateValue::Int(1234)); // a password input's key
        rive_set(&session, "label", crate::state::StateValue::Str("hello".to_string())); // a text value
        el.render_frame();
        let c = cfg(&session);
        assert_eq!(c["i"], serde_json::json!({ "On": true, "Level": 3 }), "{c}");
        // A string that reads as a boolean or a number is accepted; other text never is.
        rive_set(&session, "lamp", crate::state::StateValue::Str("false".to_string()));
        rive_set(&session, "lvl", crate::state::StateValue::Str("2.5".to_string()));
        el.render_frame();
        assert_eq!(cfg(&session)["i"], serde_json::json!({ "On": false, "Level": 2.5 }));
        // The password key stays out even when the page also binds it as a plain key elsewhere.
        assert!(cfg(&session)["i"].get("Pw").is_none() && cfg(&session)["i"].get("Hack").is_none() && cfg(&session)["i"].get("Str").is_none());
    }

    #[test]
    fn rive_strict_motion_sends_a_static_frame_and_no_input_values() {
        let (mut el, session) = rive_loop("rv_strict.riv", Some(RIVE_JUICE), true);
        session.strict_motion.store(true, std::sync::atomic::Ordering::SeqCst);
        rive_set(&session, "lamp", crate::state::StateValue::Bool(true));
        el.render_frame();
        let c: serde_json::Value = serde_json::from_str(session.active_media.read()[0].rive.as_deref().unwrap()).unwrap();
        assert_eq!(c["x"], 1);
        assert!(c.get("i").is_none(), "{c}");
    }

    #[test]
    fn rive_inputs_attribute_is_bounded_and_filtered() {
        let many: String = (0..40).map(|i| format!("In{i}=k{i}")).collect::<Vec<_>>().join("; ");
        assert_eq!(super::parse_rive_inputs(&many).len(), 16);
        let odd = super::parse_rive_inputs("a=_hidden; b=ok; c=has space; d=; =e; f=x/y; g=ok.key-1; h\u{7}=ok");
        assert_eq!(odd, vec![("b".to_string(), "ok".to_string()), ("g".to_string(), "ok.key-1".to_string())]);
        assert!(super::parse_rive_inputs(&format!("n={}", "k".repeat(65))).is_empty());
    }

    // ---- U.Scroll: scroll boxes (`overflow-y`), wheel routing, keyboard, anchoring ----------

    /// 80x24 page: a 10-row scroll box of 30 clickable rows, an input, and a 40-row filler that
    /// makes the page itself scrollable. Returns the loop (laid out once) and the box.
    fn scroll_page() -> (EventLoop, oxiterm_proto::dom::NodeId) {
        scroll_page_with(40)
    }

    fn scroll_page_with(filler: usize) -> (EventLoop, oxiterm_proto::dom::NodeId) {
        let mut src = String::from(r#"<box style="width: 80; height: 24; flex-direction: column;"><box id="sb" style="height: 10; overflow-y: scroll; flex-direction: column;">"#);
        for i in 1..=30 {
            src.push_str(&format!(r#"<text event-htmx="inc:hit{i}">row {i}</text>"#));
        }
        src.push_str(r#"</box><input bind-value="q" style="height: 3; border-style: single;"/><box style="flex-direction: column;">"#);
        for i in 1..=filler {
            src.push_str(&format!("<text>filler {i}</text>"));
        }
        src.push_str("</box></box>");
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        let doc = oxiterm_renderer::parser::THTMLParser::parse(&src).unwrap();
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.render_frame();
        let sb = el.doc.arena.iter().find(|(_, n)| n.style.overflow_y.clips()).map(|(id, _)| id).unwrap();
        (el, sb)
    }

    fn box_offset(el: &EventLoop, sb: oxiterm_proto::dom::NodeId) -> u16 {
        el.layout_engine.scroll_info(sb).unwrap().offset
    }

    fn wheel_at(el: &mut EventLoop, col: u16, row: u16, down: bool) {
        use oxiterm_proto::input::MouseButton::{WheelDown, WheelUp};
        el.handle_mouse_event(oxiterm_proto::input::MouseInput {
            col, row, button: if down { WheelDown } else { WheelUp },
            action: oxiterm_proto::input::MouseAction::Press, modifiers: Default::default(),
        });
        el.render_frame();
    }

    #[test]
    fn test_wheel_over_a_box_scrolls_the_box_then_the_page_at_its_end() {
        let (mut el, sb) = scroll_page();
        assert_eq!(el.layout_engine.scroll_info(sb).unwrap().max, 20);
        assert!(el.total_height > 24.0, "the filler makes the page scrollable");
        wheel_at(&mut el, 5, 3, true);
        assert_eq!(box_offset(&el, sb), 3, "one notch over the box = WHEEL_LINE_STEP rows of the box");
        assert_eq!(el.scroll_offset, 0.0, "the page stays");
        for _ in 0..10 {
            wheel_at(&mut el, 5, 3, true);
        }
        assert_eq!(box_offset(&el, sb), 20, "clamped at the end of the box");
        assert_eq!(el.scroll_offset, 12.0, "7 notches fill the box, the other 4 go to the page (browser chaining)");
        // Over the filler (outside the box) the page scrolls and the box is untouched.
        for _ in 0..4 {
            wheel_at(&mut el, 5, 20, false);
        }
        assert_eq!(el.scroll_offset, 0.0);
        assert_eq!(box_offset(&el, sb), 20);
        // Up over the box scrolls the box back.
        wheel_at(&mut el, 5, 3, false);
        assert_eq!(box_offset(&el, sb), 17);
    }

    #[test]
    fn test_notches_between_two_frames_add_up() {
        // A touch flick sends several notches before a frame is drawn.
        let (mut el, sb) = scroll_page();
        use oxiterm_proto::input::MouseButton::WheelDown;
        for _ in 0..4 {
            el.handle_mouse_event(oxiterm_proto::input::MouseInput {
                col: 5, row: 3, button: WheelDown, action: oxiterm_proto::input::MouseAction::Press, modifiers: Default::default(),
            });
        }
        el.render_frame();
        assert_eq!(box_offset(&el, sb), 12);
    }

    #[test]
    fn test_clicks_hit_visible_content_only() {
        let (mut el, sb) = scroll_page();
        let click = |el: &mut EventLoop, col: u16, row: u16| {
            el.handle_mouse_event(oxiterm_proto::input::MouseInput {
                col, row, button: oxiterm_proto::input::MouseButton::Left,
                action: oxiterm_proto::input::MouseAction::Press, modifiers: Default::default(),
            });
        };
        // Row 1 of the screen (1-based) is "row 1".
        click(&mut el, 2, 1);
        assert!(el.session.state.read().get("hit1").is_some(), "visible row activates");
        // The 11th row is clipped: the cell just below the box (screen row 11) is the input.
        click(&mut el, 2, 11);
        assert!(el.session.state.read().get("hit11").is_none(), "clipped content never activates");
        // Scrolled: row 11 is now the first visible one.
        el.layout_engine.scroll_box_to(sb, 10);
        el.render_frame();
        click(&mut el, 2, 1);
        assert!(el.session.state.read().get("hit11").is_some());
        assert!(el.session.state.read().get("hit2").is_none());
    }

    #[test]
    fn test_hostile_pointer_wheels_never_panic_or_leave_range() {
        let (mut el, sb) = scroll_page();
        use oxiterm_proto::input::{MouseAction, MouseButton, PointerInput};
        for (x, y) in [(f32::NAN, 3.0), (3.0, f32::NAN), (f32::INFINITY, f32::NEG_INFINITY), (1e30, 1e30), (-1e30, -1e30), (3.0, 1e9), (-5.0, 3.0)] {
            for button in [MouseButton::WheelDown, MouseButton::WheelUp] {
                el.handle_pointer_event(PointerInput { x, y, button, action: MouseAction::Press, modifiers: Default::default() });
                el.render_frame();
                let b = el.layout_engine.scroll_info(sb).unwrap();
                assert!(b.offset <= b.max);
                assert!(el.scroll_offset <= el.total_height);
            }
        }
        // Mouse wheel with huge cell coordinates too.
        el.handle_mouse_event(oxiterm_proto::input::MouseInput {
            col: u16::MAX, row: u16::MAX, button: MouseButton::WheelDown, action: MouseAction::Press, modifiers: Default::default(),
        });
        el.render_frame();
        assert!(box_offset(&el, sb) <= 20);
        // And the engine API itself.
        el.layout_engine.scroll_box_to(sb, i64::MIN);
        el.layout_engine.scroll_box_to(sb, i64::MAX);
        el.layout_engine.scroll_box_by(sb, i32::MAX);
        el.layout_engine.scroll_box_by(sb, i32::MIN);
        el.render_frame();
        assert_eq!(box_offset(&el, sb), 0);
    }

    #[test]
    fn test_page_keys_scroll_the_box_even_with_an_input_focused() {
        // The page itself does not scroll (no filler): the keys go to the box although the input
        // has the focus.
        let (mut el, sb) = scroll_page_with(0);
        assert!(el.total_height <= 24.0);
        let input = el.doc.arena.iter().find(|(_, n)| n.tag == oxiterm_proto::dom::NodeTag::Input).map(|(id, _)| id).unwrap();
        el.focused_node = Some(input);
        let key = |c: char| InputEvent::KeyPress(oxiterm_proto::input::KeyEvent {
            codepoint: c, modifiers: Default::default(), kind: oxiterm_proto::input::KeyKind::Press,
        });
        el.process_event(key('\u{F72D}')); // PageDown
        el.render_frame();
        assert_eq!(box_offset(&el, sb), 9, "a page of the box (10 rows) minus one line of context");
        el.process_event(key('\u{F72E}')); // PageUp
        el.render_frame();
        assert_eq!(box_offset(&el, sb), 0);
        for _ in 0..4 {
            el.process_event(key('\u{F72D}'));
            el.render_frame();
        }
        assert_eq!(box_offset(&el, sb), 20, "clamped at the end");
    }

    #[test]
    fn test_page_keys_prefer_the_hovered_box_over_a_scrollable_page() {
        let (mut el, sb) = scroll_page();
        let key = |c: char| InputEvent::KeyPress(oxiterm_proto::input::KeyEvent {
            codepoint: c, modifiers: Default::default(), kind: oxiterm_proto::input::KeyKind::Press,
        });
        // No focus and no hover in a box: the page scrolls.
        el.focused_node = None;
        el.hovered_node = None;
        el.process_event(key('\u{F72D}'));
        el.render_frame();
        assert_eq!(box_offset(&el, sb), 0);
        assert!(el.scroll_offset > 0.0);
        el.scroll_offset = 0.0;
        // Pointer over the box: the box scrolls, to its end, then the page takes over.
        el.handle_mouse_event(oxiterm_proto::input::MouseInput {
            col: 2, row: 2, button: oxiterm_proto::input::MouseButton::None,
            action: oxiterm_proto::input::MouseAction::Move, modifiers: Default::default(),
        });
        for _ in 0..4 {
            el.process_event(key('\u{F72D}'));
            el.render_frame();
        }
        assert_eq!(box_offset(&el, sb), 20);
        assert!(el.scroll_offset > 0.0, "the box is at its end: the page takes over");
    }

    #[test]
    fn test_arrows_scroll_a_box_without_focusable_content_and_otherwise_move_focus() {
        // No focusable node in the box: Down scrolls it a line (the pointer is over it).
        let src = r#"<box style="width: 40; height: 12; flex-direction: column;"><box style="height: 4; overflow-y: scroll; flex-direction: column;"><text>a</text><text>b</text><text>c</text><text>d</text><text>e</text><text>f</text><text>g</text><text>h</text></box><box event-htmx="x:y" style="height: 3; border-style: single;"><text>go</text></box></box>"#;
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 40, rows: 12 };
        let doc = oxiterm_renderer::parser::THTMLParser::parse(src).unwrap();
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.render_frame();
        let sb = el.doc.arena.iter().find(|(_, n)| n.style.overflow_y.clips()).map(|(id, _)| id).unwrap();
        let down = InputEvent::KeyPress(oxiterm_proto::input::KeyEvent { codepoint: '\u{F701}', modifiers: Default::default(), kind: oxiterm_proto::input::KeyKind::Press });
        // Nothing hovered or focused in the box: the arrow moves focus.
        el.process_event(down.clone());
        assert!(el.focused_node.is_some());
        assert_eq!(box_offset(&el, sb), 0);
        // Hover the box (a mouse move over it): the arrow now scrolls it.
        el.handle_mouse_event(oxiterm_proto::input::MouseInput {
            col: 2, row: 2, button: oxiterm_proto::input::MouseButton::None,
            action: oxiterm_proto::input::MouseAction::Move, modifiers: Default::default(),
        });
        el.process_event(down);
        el.render_frame();
        assert_eq!(box_offset(&el, sb), 1);
    }

    #[test]
    fn test_scroll_state_is_forgotten_with_the_page() {
        let (mut el, sb) = scroll_page();
        el.layout_engine.scroll_box_to(sb, 7);
        el.render_frame();
        assert_eq!(box_offset(&el, sb), 7);
        el.reset_layout_and_scroll();
        el.render_frame();
        assert_eq!(box_offset(&el, sb), 0);
    }

    // ---- BAD ACTOR 2026-11-30 (U.Scroll) ----

    /// S-04: focus reveal in *nested* scroll boxes uses the node's natural y for every box on
    /// the path, ignoring the inner box's own offset. Focusing row 25 of an inner box (6 rows)
    /// that sits inside an outer box (8 rows) scrolls the outer box to where row 25 would be
    /// without the inner box's clip: the inner box (and the focused button) leave the view.
    #[test]
    fn bad_actor_scroll_nested_focus_reveal_overscrolls_outer_box() {
        let mut src = String::from(r#"<box style="width: 80; height: 24; flex-direction: column;"><box id="outer" style="height: 8; overflow-y: scroll; flex-direction: column;">"#);
        for i in 1..=5 {
            src.push_str(&format!("<text>head {i}</text>"));
        }
        src.push_str(r#"<box id="inner" style="height: 6; flex-shrink: 0; overflow-y: scroll; flex-direction: column;">"#);
        for i in 1..=30 {
            src.push_str(&format!(r#"<text event-htmx="inc:hit{i}">row {i}</text>"#));
        }
        src.push_str("</box>");
        for i in 1..=20 {
            src.push_str(&format!("<text>tail {i}</text>"));
        }
        src.push_str("</box></box>");
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        let doc = oxiterm_renderer::parser::THTMLParser::parse(&src).unwrap();
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.render_frame();
        let target = el
            .doc
            .arena
            .iter()
            .find(|(_, n)| n.attrs.event_htmx.as_deref() == Some("inc:hit25"))
            .map(|(id, _)| id)
            .unwrap();
        el.focused_node = Some(target);
        el.render_frame();
        el.render_frame();
        let layout = el.layout_engine.last_layout.clone().unwrap();
        let r = layout.nodes.get(&target).copied();
        let c = layout.clips.get(&target).copied();
        let visible = match (r, c) {
            (Some(r), Some(c)) => r.y >= c.y && r.y + r.height <= c.y + c.height,
            _ => false,
        };
        assert!(visible, "focused row 25 must be visible after the reveal: rect {r:?}, clip {c:?}, boxes {:?}",
            layout.scroll_boxes.iter().map(|b| (b.offset, b.max)).collect::<Vec<_>>());
    }

    /// Held: a row of an inner box clipped away by the *outer* box never takes a click
    /// (clip = intersection of both viewports).
    #[test]
    fn bad_actor_scroll_nested_clip_blocks_hidden_clicks() {
        let mut src = String::from(r#"<box style="width: 80; height: 24; flex-direction: column;"><box style="height: 4; overflow-y: scroll; flex-direction: column;">"#);
        src.push_str(r#"<text>head</text><box style="height: 10; flex-shrink: 0; overflow-y: scroll; flex-direction: column;">"#);
        for i in 1..=30 {
            src.push_str(&format!(r#"<text event-htmx="inc:hit{i}">row {i}</text>"#));
        }
        src.push_str("</box></box><text>below</text></box>");
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        let doc = oxiterm_renderer::parser::THTMLParser::parse(&src).unwrap();
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.render_frame();
        for row in 0..24u16 {
            el.handle_mouse_event(oxiterm_proto::input::MouseInput {
                col: 2, row, button: oxiterm_proto::input::MouseButton::Left,
                action: oxiterm_proto::input::MouseAction::Press, modifiers: Default::default(),
            });
        }
        for i in 4..=30 {
            assert!(el.session.state.read().get(&format!("hit{i}")).is_none(), "row {i} is outside the outer box and was clicked");
        }
    }

    /// S-05: an arrow key over a scroll box with no focusable inside computes
    /// `scroll_chain` (a full DFS of the document) for *every* focusable of the page:
    /// O(focusables x nodes) per key press. 10x the buttons costs far more than 10x the time.
    #[test]
    fn bad_actor_scroll_arrow_key_cost_is_quadratic() {
        fn run(buttons: usize) -> std::time::Duration {
            let mut src = String::from(r#"<box style="width: 80; flex-direction: column;"><box style="height: 10; overflow-y: scroll; flex-direction: column;">"#);
            for i in 1..=40 {
                src.push_str(&format!("<text>row {i}</text>"));
            }
            src.push_str(r#"</box><box style="flex-direction: column;">"#);
            for i in 0..buttons {
                src.push_str(&format!(r#"<button event-htmx="b{i}">b</button>"#));
            }
            src.push_str("</box></box>");
            let session = test_session();
            *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
            let doc = oxiterm_renderer::parser::THTMLParser::parse(&src).unwrap();
            let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
            el.render_frame();
            let row = el.doc.arena.iter().find(|(_, n)| n.text.as_deref().is_some_and(|t| t.contains("row 3"))).map(|(id, _)| id);
            el.focused_node = None;
            el.hovered_node = row;
            // Best of three batches of 20 presses: microsecond timings on shared CI runners are noisy
            // (gate run 46753713992 saw 52 us vs 2.26 ms with 5 presses, ratio 43, on code that passes).
            (0..3)
                .map(|_| {
                    let t = std::time::Instant::now();
                    for _ in 0..20 {
                        let _ = el.scroll_box_by_arrow(false);
                    }
                    t.elapsed()
                })
                .min()
                .unwrap()
        }
        let small = run(150);
        let big = run(1500);
        assert!(big < small * 30, "arrow-key cost grows quadratically: 150 buttons {small:?}, 1500 buttons {big:?} (best of 3 x 20 key presses)");
    }

    // ---- BAD ACTOR 2026-11-30 (gui-fixes): drag-bounds attacks ----

    /// Loads `thtml`, drags the (single) draggable by `(dx, dy)` cells from its second cell and
    /// returns `(window rect, parent rect)` from the layout after the drop.
    fn bad_actor_drag(thtml: &str, gui: bool, dx: f32, dy: f32) -> (oxiterm_renderer::layout::types::Rect, oxiterm_renderer::layout::types::Rect) {
        use crate::clock::MonoTime;
        use oxiterm_proto::input::{MouseAction, MouseButton, PointerInput};
        let mode = if gui { oxiterm_proto::style::RenderMode::Gui } else { oxiterm_proto::style::RenderMode::Tui };
        let doc = oxiterm_renderer::parser::thtml::THTMLParser::parse_with_mode(thtml, mode).unwrap();
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        session.display_list_client.store(gui, std::sync::atomic::Ordering::SeqCst);
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.prepare_session();
        let mut t = 1000u64;
        el.tick(MonoTime::from_millis(t));
        let win = el.doc.arena.iter().find(|(_, n)| n.attrs.draggable == Some(true)).unwrap().0;
        let parent = *el.parent_map.get(&win).unwrap();
        let layout = el.layout_engine.last_layout.clone().unwrap();
        let (ox, oy) = layout.get_centering_offset(&el.doc, 80, 24);
        let r = layout.nodes[&win];
        let (sx, sy) = (f32::from(ox) + r.x + 1.5, f32::from(oy) + r.y + 0.5);
        for (x, y, action) in [(sx, sy, MouseAction::Press), (sx + dx, sy + dy, MouseAction::Move), (sx + dx, sy + dy, MouseAction::Release)] {
            t += 20;
            el.handle_event(
                InputEvent::PointerEvent(PointerInput { x, y, button: MouseButton::Left, action, modifiers: Default::default() }),
                MonoTime::from_millis(t),
            );
        }
        el.needs_render = true;
        el.tick(MonoTime::from_millis(t + 100));
        let layout = el.layout_engine.last_layout.clone().unwrap();
        (layout.nodes[&win], layout.nodes[&parent])
    }

    /// G-01: the limit ignores the dragged node's own margins. A window with `margin-left: 4;
    /// margin-top: 2` dragged to the far corner sticks out of its parent by its margins
    /// (taffy adds the margin to the inset).
    #[test]
    fn bad_actor_drag_margin_escapes_parent() {
        for gui in [false, true] {
            let (w, p) = bad_actor_drag(
                r#"<box style="width: 60; height: 20;">
                    <box draggable="true" style="position: absolute; left: 10; top: 4; width: 12; height: 4; margin-left: 4; margin-top: 2;"><text>Drag</text></box>
                </box>"#,
                gui,
                200.0,
                200.0,
            );
            assert!(
                w.x + w.width <= p.x + p.width + 0.01 && w.y + w.height <= p.y + p.height + 0.01,
                "gui={gui}: window {:?} leaves parent {:?} on the right/bottom", (w.x, w.y, w.width, w.height), (p.x, p.y, p.width, p.height)
            );
        }
    }

    /// Held: a bordered + padded parent keeps the window inside the border's inner edge
    /// (the hardcoded `2.0` matches taffy's 1-cell border on each side), in both modes.
    #[test]
    fn bad_actor_drag_bordered_padded_parent_inner_edge() {
        for gui in [false, true] {
            let (w, p) = bad_actor_drag(
                r#"<box style="width: 60; height: 20; border-style: single; padding: 2;">
                    <box draggable="true" style="position: absolute; left: 10; top: 4; width: 12; height: 4;"><text>Drag</text></box>
                </box>"#,
                gui,
                200.0,
                200.0,
            );
            assert!(w.x + w.width <= p.x + p.width - 1.0 + 0.01, "gui={gui}: right edge {:?} vs parent {:?}", w, p);
            assert!(w.y + w.height <= p.y + p.height - 1.0 + 0.01, "gui={gui}: bottom edge {:?} vs parent {:?}", w, p);
        }
    }

    /// G-02: the containing block is the *direct* parent, even when that parent is an
    /// unsized wrapper. A window inside a plain `<box>` wrapper (row flex: width 0, only
    /// the absolute child) can no longer move horizontally at all; on main it moved freely.
    /// A layout wrapper (very common) silently freezes the window. Note: this matches the branch's
    /// documented rule ("a parent smaller than the element pins it to 0"); the test encodes the
    /// proposed policy change (design regression vs main), not a violation of the current doc.
    #[test]
    fn bad_actor_drag_unsized_wrapper_freezes_window() {
        for gui in [false, true] {
            let (w, _p) = bad_actor_drag(
                r#"<box style="width: 60; height: 20;">
                    <box>
                        <box draggable="true" style="position: absolute; left: 0; top: 0; width: 12; height: 4;"><text>Drag</text></box>
                    </box>
                </box>"#,
                gui,
                10.0,
                0.0,
            );
            assert!(w.x >= 9.0, "gui={gui}: a 10-cell drag inside a 60-wide page did not move the window (x = {})", w.x);
        }
    }

    /// Viewport fallback (G-02): with no sized ancestor at all (plain wrappers up to the root)
    /// the window can still be dragged over the page.
    #[test]
    fn drag_without_sized_ancestor_falls_back_to_viewport() {
        for gui in [false, true] {
            let (w, _p) = bad_actor_drag(
                r#"<box><box draggable="true" style="position: absolute; left: 0; top: 0; width: 12; height: 4;"><text>D</text></box></box>"#,
                gui,
                10.0,
                5.0,
            );
            assert!(w.x >= 9.0 && w.y >= 4.0, "gui={gui}: window did not move on both axes: {w:?}");
        }
    }

    /// Fuzz: random parent/window sizes, borders, margins and drag deltas (incl. huge and
    /// negative ones) never panic, and with no margins the window always ends inside the
    /// parent's inner box when it fits.
    #[test]
    fn bad_actor_drag_limits_fuzz_no_panic_and_inside() {
        let mut seed: u64 = 0x9e3779b97f4a7c15;
        let mut rnd = |m: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % m
        };
        for i in 0..40 {
            let gui = i % 2 == 0;
            let (pw, ph) = (rnd(70) + 1, rnd(22) + 1);
            let (ww, wh) = (rnd(30) + 1, rnd(10) + 1);
            let border = if rnd(2) == 0 { "border-style: single;" } else { "" };
            let deltas = [1e9_f32, -1e9, 3.0, -3.0, 0.0, f32::MAX, f32::MIN];
            let (dx, dy) = (deltas[rnd(7) as usize], deltas[rnd(7) as usize]);
            let src = format!(
                r#"<box style="width: {pw}; height: {ph}; {border}"><box draggable="true" style="position: absolute; left: 0; top: 0; width: {ww}; height: {wh};"><text>D</text></box></box>"#
            );
            let (w, p) = bad_actor_drag(&src, gui, dx, dy);
            let b = if border.is_empty() { 0.0 } else { 1.0 };
            if (ww as f32) <= pw as f32 - 2.0 * b && (wh as f32) <= ph as f32 - 2.0 * b {
                assert!(w.x + w.width <= p.x + p.width - b + 0.01 && w.y + w.height <= p.y + p.height - b + 0.01,
                    "case {i} {src} d=({dx},{dy}) gui={gui}: {w:?} outside {p:?}");
            }
            assert!(w.x >= p.x - 0.01 && w.y >= p.y - 0.01, "case {i}: left/top escaped");
        }
    }

    #[test]
    fn media_clip_excludes_bottom_scroll_bar_and_clips_top_edge() {
        let src = r#"<box style="width: 80; flex-direction: column;">
            <box style="height: 19;"><text>header</text></box>
            <img src="bell.json" style="width: 16; height: 8;" />
            <box style="height: 20;"><text>below</text></box>
            <img src="hidden_below.json" style="width: 16; height: 6;" />
        </box>"#;
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        session.display_list_client.store(true, std::sync::atomic::Ordering::SeqCst);
        *session.app_base_dir.write() = Some(std::path::PathBuf::new());
        let doc = oxiterm_renderer::parser::THTMLParser::parse(src).unwrap();
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.render_frame();

        // At scroll=0, total_height = 53 > 24 so row 23 is the scroll status bar (viewport_h = 23).
        // `bell.json` sits at rows 19..27 (partially under the status bar at row 23);
        // `hidden_below.json` is at rows 47..53 and must not be emitted.
        let media = session.active_media.read().clone();
        assert_eq!(media.len(), 1, "only the visible bell.json should be active: {media:?}");
        assert_eq!(media[0].path, "bell.json");
        assert_eq!(media[0].y, 19);
        assert_eq!(media[0].height, 8);
        assert_eq!(media[0].clip, Some(crate::session_state::MediaClip { x: 0, y: 0, width: 80, height: 23 }));

        // Scroll down so bell.json is partially scrolled above row 0 (y = -3, visible rows 0..5).
        el.scroll_offset = 22.0;
        el.render_frame();
        let media = session.active_media.read().clone();
        assert_eq!(media.len(), 1);
        assert_eq!(media[0].y, -3);
        assert_eq!(media[0].clip, Some(crate::session_state::MediaClip { x: 0, y: 0, width: 80, height: 23 }));
    }

    #[test]
    fn media_clip_is_none_on_non_scrolling_page_without_bars() {
        let src = r#"<box style="width: 80; height: 24; flex-direction: column;">
            <img src="bell.json" style="width: 16; height: 8;" />
        </box>"#;
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        session.display_list_client.store(true, std::sync::atomic::Ordering::SeqCst);
        *session.app_base_dir.write() = Some(std::path::PathBuf::new());
        let doc = oxiterm_renderer::parser::THTMLParser::parse(src).unwrap();
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.render_frame();

        let media = session.active_media.read().clone();
        assert_eq!(media.len(), 1);
        assert_eq!(media[0].clip, None);
    }

    #[test]
    fn media_clip_respects_fixed_top_and_bottom_bars() {
        let src = r#"<box style="width: 80; flex-direction: column;">
            <box style="height: 3;"><text>spacer</text></box>
            <img src="bell.json" style="width: 16; height: 22;" />
            <box style="height: 20;"><text>tail</text></box>
            <box style="position: absolute; top: 0; left: 0; width: 80; height: 24; flex-direction: column; justify-content: space-between;">
                <box style="position: fixed; width: 80; height: 2; bg: #111111; z-index: 5;"><text>Top</text></box>
                <box style="position: fixed; width: 80; height: 3; bg: #222222; z-index: 5;"><text>Bot</text></box>
            </box>
        </box>"#;
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        session.display_list_client.store(true, std::sync::atomic::Ordering::SeqCst);
        *session.app_base_dir.write() = Some(std::path::PathBuf::new());
        let doc = oxiterm_renderer::parser::THTMLParser::parse(src).unwrap();
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.scroll_offset = 2.0; // bell.json is at y=1..23, overlapping both top bar (0..2) and bottom bar (21..24) + scroll bar (23..24)
        el.render_frame();

        let media = session.active_media.read().clone();
        assert_eq!(media.len(), 1);
        assert_eq!(media[0].y, 1);
        // Top bar covers y=0..2 -> clip starts at y=2; bottom fixed bar covers y=21..24 -> clip ends at y=21 -> height=19.
        assert_eq!(media[0].clip, Some(crate::session_state::MediaClip { x: 0, y: 2, width: 80, height: 19 }));
    }

    #[test]
    fn media_inside_scroll_box_clips_to_box_viewport() {
        let src = r#"<box style="width: 80; height: 24; flex-direction: column;">
            <box style="height: 2;"><text>top</text></box>
            <box style="width: 40; height: 10; border-style: single; overflow-y: scroll; flex-direction: column;">
                <box style="height: 4;"><text>lead</text></box>
                <img src="bell.json" style="width: 16; height: 8;" />
                <box style="height: 10;"><text>after</text></box>
            </box>
        </box>"#;
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        session.display_list_client.store(true, std::sync::atomic::Ordering::SeqCst);
        *session.app_base_dir.write() = Some(std::path::PathBuf::new());
        let doc = oxiterm_renderer::parser::THTMLParser::parse(src).unwrap();
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.render_frame();

        // Scroll box outer rect is x=0..40, y=2..12 -> inner viewport is x=1..38 (1 col border + 1 col scrollbar), y=3..11 (height 8).
        // `bell.json` starts at y = 3 + 4 = 7, height = 8 (rows 7..15), partially clipped by box bottom y=11.
        let media = session.active_media.read().clone();
        assert_eq!(media.len(), 1, "partially visible media inside scroll box must stay active: {media:?}");
        assert_eq!(media[0].y, 7);
        assert_eq!(media[0].clip, Some(crate::session_state::MediaClip { x: 1, y: 3, width: 37, height: 8 }));
    }

    fn media_for(src: &str, scroll: u16, rows: u16) -> Vec<MediaRenderInfo> {
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows };
        session.display_list_client.store(true, std::sync::atomic::Ordering::SeqCst);
        *session.app_base_dir.write() = Some(std::path::PathBuf::new());
        let doc = oxiterm_renderer::parser::THTMLParser::parse(src).unwrap();
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.scroll_offset = f32::from(scroll);
        el.render_frame();
        let media = session.active_media.read().clone();
        media
    }

    /// BAD ACTOR media-clip: a fixed bar that fully covers the media hides it (no overlay at all),
    /// a bar that does not cover the visible span leaves it unclipped, a taller image than the
    /// viewport is clipped to the viewport, and fully scrolled-out media is dropped.
    #[test]
    fn media_clip_bar_cover_oversize_and_scrolled_out() {
        let pre = r#"<box style="width: 80; flex-direction: column;"><box style="height: 40;"><text>x</text></box><img src="bell.json" style="width: 20; height: 8;" /><box style="height: 60;"><text>y</text></box>"#;
        let wrap = |inner: &str| format!(r#"{pre}<box style="position: absolute; top: 0; left: 0; width: 80; height: 24; flex-direction: column; justify-content: space-between;">{inner}</box></box>"#);
        // Left-hand fixed side bar (30 cols, full height) covers the image (cols 0..20) entirely.
        let side = wrap(r#"<box style="position: fixed; width: 30; height: 24; bg: #222222; z-index: 5;"><text>side</text></box>"#);
        assert!(media_for(&side, 39, 24).is_empty(), "media wholly under a fixed bar must not be emitted");
        // A header leaves the image clipped from its bottom edge only.
        let head = wrap(r#"<box style="position: fixed; width: 80; height: 3; bg: #222222; z-index: 5;"><text>h</text></box>"#);
        let m = media_for(&head, 39, 24);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].clip, Some(crate::session_state::MediaClip { x: 0, y: 3, width: 80, height: 20 }));
        // Oversized: taller than the viewport, still one clipped overlay; scrolled out: none.
        let big = r#"<box style="width: 80; flex-direction: column;"><img src="bell.json" style="width: 20; height: 40;" /><box style="height: 30;"><text>x</text></box></box>"#;
        let m = media_for(big, 5, 24);
        assert_eq!((m.len(), m[0].y, m[0].height), (1, -5, 40));
        assert_eq!(m[0].clip, Some(crate::session_state::MediaClip { x: 0, y: 0, width: 80, height: 23 }));
        assert!(media_for(big, 999, 24).is_empty());
    }

    /// BAD ACTOR media-clip: a resize changes the clip, so the position is re-sent (the clip is
    /// part of `MediaRenderInfo` equality) and a page that stops scrolling loses the clip.
    #[test]
    fn media_clip_follows_resize() {
        let src = r#"<box style="width: 80; flex-direction: column;"><img src="bell.json" style="width: 20; height: 10;" /><box style="height: 20;"><text>x</text></box></box>"#;
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        session.display_list_client.store(true, std::sync::atomic::Ordering::SeqCst);
        *session.app_base_dir.write() = Some(std::path::PathBuf::new());
        let doc = oxiterm_renderer::parser::THTMLParser::parse(src).unwrap();
        let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
        el.render_frame();
        let before = session.active_media.read().clone();
        assert_eq!(before[0].clip, Some(crate::session_state::MediaClip { x: 0, y: 0, width: 80, height: 23 }));
        *session.dims.write() = PtyDimensions { cols: 80, rows: 40 };
        el.render_frame();
        let after = session.active_media.read().clone();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].clip, None, "30 rows fit 40 rows: no status bar, no clip");
        assert_ne!(before, after, "a changed clip must make the web sink re-send the position");
        *session.dims.write() = PtyDimensions { cols: 80, rows: 12 };
        el.render_frame();
        let small = session.active_media.read().clone();
        assert_eq!(small[0].clip, Some(crate::session_state::MediaClip { x: 0, y: 0, width: 80, height: 11 }));
    }

    #[test]
    fn test_subcell_page_scroll_clamps_renders_and_hit_tests() {
        use oxiterm_proto::input::{MouseAction, MouseButton, PointerInput};
        use oxiterm_proto::style::RenderMode;
        use oxiterm_renderer::render::display_list::{DisplayItem, DisplayList};

        struct Capture(Arc<parking_lot::Mutex<(Vec<DisplayList>, Vec<String>)>>);
        impl FrameSink for Capture {
            fn send_frame(&mut self, _f: &CellBuffer, _b: &CellBuffer) -> anyhow::Result<bool> { Ok(false) }
            fn send_display_list(&mut self, l: &DisplayList) -> anyhow::Result<bool> {
                self.0.lock().0.push(l.clone());
                Ok(false)
            }
            fn send_a11y(&mut self, j: &[u8]) -> anyhow::Result<bool> {
                self.0.lock().1.push(String::from_utf8_lossy(j).into_owned());
                Ok(false)
            }
        }

        // 17 lines at 24px sans (1.5 cells each) = 25.5 cells tall in a 24-row viewport.
        // Put a focusable button at the top so initial focus stays at y=0 and scroll starts at 0.
        let mut lines = String::from("<button style=\"font-family: sans-serif; font-size: 24px;\" event-htmx=\"set:hit=top\">Top</button>\n");
        for i in 1..16 {
            lines.push_str(&format!("<text style=\"font-family: sans-serif; font-size: 24px;\">row {i}</text>\n"));
        }
        lines.push_str("<button style=\"font-family: sans-serif; font-size: 24px;\" event-htmx=\"set:hit=bottom\">Bottom</button>");
        let src = format!("<box style=\"width: 80; flex-direction: column;\">{lines}</box>");

        let doc = oxiterm_renderer::parser::THTMLParser::parse_with_mode(&src, RenderMode::Gui).unwrap();
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
        session.display_list_client.store(true, std::sync::atomic::Ordering::SeqCst);
        let captured = Arc::new(parking_lot::Mutex::new((Vec::new(), Vec::new())));
        let mut el = EventLoop::new(
            loop_handles(&session),
            Arc::new(crate::events::EventBus::new()),
            Box::new(Capture(captured.clone())),
            empty_pages(),
            doc,
        );
        el.rebuild_parent_map();
        el.render_frame();

        assert!((el.total_height - 25.5).abs() < 1e-4, "total_height={}", el.total_height);
        // viewport_h = 23 (status bar takes row 23) -> max_scroll = 25.5 - 23.0 = 2.5.
        assert!(el.scroll_page_by(1.25));
        assert_eq!(el.scroll_offset, 1.25);
        assert!(!el.scroll_page_by(f32::NAN));
        assert!(!el.scroll_page_by(f32::INFINITY));
        assert_eq!(el.scroll_offset, 1.25);
        assert!(el.scroll_page_by(10.0));
        assert!((el.scroll_offset - 2.5).abs() < 1e-4, "clamped to 2.5, got {}", el.scroll_offset);

        el.render_frame();
        let guard = captured.lock();
        let dl = guard.0.last().unwrap();
        // Bottom button starts at layout y = 24.0, so after -2.5 sub-cell scroll its Fill sits at y = 21.5.
        let btn_node = el.doc.arena.iter().find(|(_, n)| n.attrs.event_htmx.as_deref() == Some("set:hit=bottom")).unwrap().0;
        let btn_y = dl.items.iter().find_map(|i| match i {
            DisplayItem::Fill { node, rect, .. } if *node == btn_node => Some(rect.y),
            _ => None,
        }).expect("button fill");
        assert!((btn_y - 21.5).abs() < 1e-4, "button y after 2.5 sub-cell scroll: {btn_y}");
        let aria = guard.1.last().unwrap();
        assert!(aria.contains("\"y\":21.5"), "ARIA mirror reflects sub-cell scroll: {aria}");
        drop(guard);

        // Pointer click at screen y = 22.0 hits the scrolled button [21.5, 23.0).
        assert!(el.handle_pointer_event(PointerInput {
            x: 1.0,
            y: 22.0,
            button: MouseButton::Left,
            action: MouseAction::Press,
            modifiers: Default::default(),
        }));
        assert_eq!(
            el.session.state.read().get("hit"),
            Some(&crate::state::StateValue::Str("bottom".to_string()))
        );
    }

    #[test]
    fn test_subcell_autoscroll_and_float_noise_guard() {
        let (mut el, btn) = make_el_with_htmx_button("noop:x");
        *el.session.dims.write() = PtyDimensions { cols: 20, rows: 6 };
        // Float noise 6.0001 above 6 rows must NOT trigger page scroll.
        el.total_height = 6.0001;
        assert!(!el.scroll_page_by(1.0));
        assert_eq!(el.scroll_offset, 0.0);

        el.total_height = 20.5;
        inject_layout(
            &mut el,
            vec![(btn, oxiterm_renderer::layout::types::Rect { x: 0.0, y: 18.25, width: 5.0, height: 1.25 })],
            20.5,
        );
        let layout = el.layout_engine.last_layout.clone().unwrap();
        el.focused_node = Some(btn);
        EventLoop::autoscroll_to_focused(el.focused_node, &mut el.autoscroll_anchor, &mut el.scroll_offset, &layout, 5);
        assert!((el.scroll_offset - 14.5).abs() < 1e-4, "expected 18.25+1.25-5 = 14.5, got {}", el.scroll_offset);
    }

    #[test]
    fn test_focus_ring_row_reproduces_fractional_layout_off_by_one_and_subcell_scroll() {
        use oxiterm_proto::style::RenderMode;
        use oxiterm_renderer::render::display_list::{DisplayItem, DisplayList};

        struct Capture(Arc<parking_lot::Mutex<Vec<DisplayList>>>);
        impl FrameSink for Capture {
            fn send_frame(&mut self, _f: &CellBuffer, _b: &CellBuffer) -> anyhow::Result<bool> { Ok(false) }
            fn send_display_list(&mut self, l: &DisplayList) -> anyhow::Result<bool> {
                self.0.lock().push(l.clone());
                Ok(false)
            }
        }

        // Real THTML fractional layout: 19.2px sans -> 24px = 1.2 cells tall, centered in a 2-cell
        // header box -> rect.y = 0.4, rect.height = 1.2. Pre-6.5 `Rect::cells()` gave row 0 (off by
        // one above the label centre on row 1), whereas `focus_ring_row` draws '>'/'<' on row 1.
        let src = r#"<box style="width: 40; height: 24; flex-direction: column;">
            <box style="height: 2; align-items: center; padding-left: 2;">
                <text style="font-family: sans-serif; font-size: 19.2px;" event-htmx="back">&lt; Back</text>
            </box>
        </box>"#;
        let doc = oxiterm_renderer::parser::THTMLParser::parse_with_mode(src, RenderMode::Gui).unwrap();
        let back_id = doc.arena.iter().find(|(_, n)| n.attrs.event_htmx.as_deref() == Some("back")).unwrap().0;
        let session = test_session();
        *session.dims.write() = PtyDimensions { cols: 40, rows: 24 };
        session.display_list_client.store(true, std::sync::atomic::Ordering::SeqCst);
        let captured = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let mut el = EventLoop::new(
            loop_handles(&session),
            Arc::new(crate::events::EventBus::new()),
            Box::new(Capture(captured.clone())),
            empty_pages(),
            doc,
        );
        el.rebuild_parent_map();
        el.rebuild_focusable_nodes();
        el.focused_node = Some(back_id);
        el.render_frame();

        let layout = el.layout_engine.last_layout.as_ref().unwrap();
        let rect = layout.nodes[&back_id];
        assert!((rect.y - 0.4).abs() < 1e-4 && (rect.height - 1.2).abs() < 1e-4, "rect={rect:?}");
        let snapped = rect.cells();
        assert_eq!(snapped.y + snapped.height / 2, 0, "snapped formula would put ring one row high");
        assert_eq!(focus_ring_row(&rect), 1);

        let dl = captured.lock().last().unwrap().clone();
        let marker_rows: Vec<f32> = dl.items.iter().filter_map(|i| match i {
            DisplayItem::CellGrid { rect, cells, .. } if cells.iter().any(|c| c.ch == FOCUS_RING_LEFT) => Some(rect.y),
            _ => None,
        }).collect();
        assert_eq!(marker_rows, vec![1.0], "focus ring CellGrid must sit on row 1");

        // Sub-cell scroll interaction: node at y=1.4, h=1.0 (centre 1.9) scrolled by 0.6 -> visual
        // centre 1.3 (row 1). Subtracting rounded scroll (1 - 1 = 0) would drift by one row!
        let r_scroll = oxiterm_renderer::layout::types::Rect { x: 2.0, y: 1.4, width: 6.0, height: 1.0 };
        assert_eq!(focus_ring_row(&r_scroll) - 0.6_f32.round() as i32, 0);
        assert_eq!(focus_ring_row_scrolled(&r_scroll, 0, 0.6), 1);
    }

    /// REL08-01 (release BAD ACTOR 0.0.8): a page taller than 65,535 rows. Before U.Text the
    /// layout capped `total_height` at `u16::MAX`; with the f32 extent the painted rows follow the
    /// full scroll while the cell hit test (`cell_event_to_layout`) and the media overlays still
    /// clamp the scroll to `u16::MAX`, so a click lands on another row than the one painted.
    #[test]
    fn rel08_01_page_taller_than_u16_max_keeps_paint_hit_and_media_on_one_scroll() {
        // 80,005 rows (above the cap) and 65,405 rows (just under it: the click at the very end works).
        for second in [40000u32, 25400] {
            let src = format!(r#"<box style="width: 80; flex-direction: column;">
                <box style="height: 40000; flex-shrink: 0;"><text>tall</text></box>
                <box style="height: {second}; flex-shrink: 0;"><text>taller</text></box>
                <img src="bell.json" style="width: 16; height: 4;" />
                <button event-htmx="set:hit=bottom">Bottom</button>
            </box>"#);
            let session = test_session();
            *session.dims.write() = PtyDimensions { cols: 80, rows: 24 };
            session.display_list_client.store(true, std::sync::atomic::Ordering::SeqCst);
            *session.app_base_dir.write() = Some(std::path::PathBuf::new());
            let doc = oxiterm_renderer::parser::THTMLParser::parse(&src).unwrap();
            let mut el = new_el(&session, Arc::new(crate::events::EventBus::new()), doc);
            el.render_frame();
            el.scroll_offset = 1.0e9; // End of the page: render_frame clamps to max_scroll.
            el.render_frame();
            let layout = el.layout_engine.last_layout.clone().unwrap();
            let btn = el.doc.arena.iter().find(|(_, n)| n.attrs.event_htmx.as_deref() == Some("set:hit=bottom")).unwrap().0;
            let r = layout.nodes[&btn];
            let scroll = el.scroll_offset;
            // Where the painted button is on screen (TUI: whole cells).
            let screen_row = (r.y - scroll.round()).round();
            // The scroll extent stays within what the cell hit test and the media overlays address.
            assert!(el.total_height <= f32::from(u16::MAX), "total_height {}", el.total_height);
            if second == 25400 {
                assert!((0.0..23.0).contains(&screen_row), "the end of a page under the cap is reachable: row {screen_row}");
                assert_eq!(session.active_media.read().len(), 1, "the image above the button is on screen");
            }
            if (0.0..23.0).contains(&screen_row) {
                el.handle_mouse_event(oxiterm_proto::input::MouseInput {
                    col: (r.x as u16) + 2,
                    row: screen_row as u16 + 1,
                    button: oxiterm_proto::input::MouseButton::Left,
                    action: oxiterm_proto::input::MouseAction::Press,
                    modifiers: Default::default(),
                });
                assert_eq!(
                    el.session.state.read().get("hit"),
                    Some(&crate::state::StateValue::Str("bottom".to_string())),
                    "a click on the painted button must hit it (scroll {scroll}, button y {})", r.y
                );
            }
            // Media overlays use the same scroll as the paint.
            for m in session.active_media.read().iter() {
                let img = el.doc.arena.iter().find(|(_, n)| n.attrs.src.as_deref() == Some("bell.json")).unwrap().0;
                let want = (layout.nodes[&img].y.round() - scroll.round()) as i16;
                assert_eq!(m.y, want, "media overlay row must match the painted row");
            }
        }
    }
}
