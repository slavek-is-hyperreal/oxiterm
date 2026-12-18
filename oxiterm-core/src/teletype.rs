//! Archaic level `A5`: dumb terminal / teletype (stage U.Archaic).
//!
//! No cursor addressing and no escape sequences at all. The page is printed top-down as plain
//! text, and every interactive element (button, link/action, input) gets a number `[n]`. The user
//! types the number and Enter; an input then asks for its value on a line. After a state change
//! the **whole** changed page is printed again (a diff would be unreadable on paper); an
//! unchanged page is not printed twice, and changes that nobody asked for (an App Server push,
//! a timer) are printed at most once per [`UNSOLICITED_MIN_GAP`].
//!
//! This module is pure: it builds the page text and runs the line editor. The event loop owns
//! the wiring (it applies the chosen action and writes the bytes through
//! [`FrameSink::send_teletype`](oxiterm_renderer::FrameSink::send_teletype)).
//!
//! Output alphabet: printable ASCII, `\r\n`, and `\b` (the echo of a Backspace as `\b \b`).
//! Everything that came from the page or the App Server is filtered to printable ASCII, so a
//! hostile page can never smuggle an escape sequence to the terminal.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::time::Duration;

use oxiterm_proto::dom::{NodeId, NodeTag};
use oxiterm_proto::style::{ArchaicLevel, TerminalProfile};
use oxiterm_renderer::document::THTMLDocument;
use oxiterm_renderer::layout::types::LayoutResult;
use oxiterm_renderer::render::archaic::{downgrade_buffer, fallback_glyph_1col};
use oxiterm_renderer::render::buffer::Cell;
use oxiterm_renderer::render::renderer::Renderer;
use oxiterm_renderer::CellBuffer;

use crate::clock::MonoTime;
use crate::state::{StateManager, StateValue};

/// Minimum gap between two page prints that no keystroke asked for.
pub const UNSOLICITED_MIN_GAP: Duration = Duration::from_secs(2);
/// Longest line the editor accepts (menu command or input value), in characters.
pub const MAX_LINE_CHARS: usize = 1024;
/// Most rows of one printed page (a hostile or runaway page cannot print forever).
pub const MAX_PAGE_ROWS: usize = 400;
/// Most numbered choices listed.
pub const MAX_CHOICES: usize = 99;

/// Width the page is laid out at: the terminal's width, or 72 when it did not say (or said
/// something below 32). Capped at 132.
pub fn page_width(cols: u16) -> u16 {
    if cols < 32 { 72 } else { cols.min(132) }
}

/// What kind of element a numbered choice is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChoiceKind {
    /// A `<button>`.
    Button,
    /// An element whose action loads a page (`*.thtml`) or opens an address (`open:`).
    Link,
    /// Any other element with an action.
    Action,
    /// A text `<input>`.
    Input {
        /// Masked field (`type="password"`): the value is never printed.
        password: bool,
    },
}

/// One numbered, activatable element of the printed page.
#[derive(Debug, Clone)]
pub struct Choice {
    /// The element.
    pub id: NodeId,
    /// Its kind.
    pub kind: ChoiceKind,
    /// A short printable label (button text, input placeholder or name).
    pub label: String,
    /// Current value (inputs only; empty for a password field).
    pub value: String,
}

/// A page as printed: body text and the numbered choices.
#[derive(Debug, Clone)]
pub struct Page {
    /// The body lines (printable ASCII, no trailing spaces).
    pub lines: Vec<String>,
    /// The choices; the `i`-th one is printed as `[i + 1]`.
    pub choices: Vec<Choice>,
}

impl Page {
    /// Hash of everything that is printed (body + choices), to detect "page unchanged".
    pub fn fingerprint(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.lines.hash(&mut h);
        for c in &self.choices {
            (c.id.0, c.label.as_str(), c.value.as_str(), matches!(c.kind, ChoiceKind::Input { .. })).hash(&mut h);
        }
        h.finish()
    }

    /// The printable form: blank line, the body, the choices menu.
    pub fn render(&self) -> String {
        let mut out = String::new();
        out.push_str("\r\n");
        for l in &self.lines {
            out.push_str(l);
            out.push_str("\r\n");
        }
        out.push_str("\r\n");
        if self.choices.is_empty() {
            out.push_str("(nothing to choose on this page)\r\n");
        } else {
            out.push_str("Choices:\r\n");
            for (i, c) in self.choices.iter().enumerate() {
                let n = i + 1;
                match c.kind {
                    ChoiceKind::Button => out.push_str(&format!(" [{n}] button: {}\r\n", c.label)),
                    ChoiceKind::Link => out.push_str(&format!(" [{n}] link: {}\r\n", c.label)),
                    ChoiceKind::Action => out.push_str(&format!(" [{n}] action: {}\r\n", c.label)),
                    ChoiceKind::Input { password: true } => {
                        out.push_str(&format!(" [{n}] input: {} (hidden)\r\n", c.label));
                    }
                    ChoiceKind::Input { password: false } => {
                        out.push_str(&format!(" [{n}] input: {} = \"{}\"\r\n", c.label, c.value));
                    }
                }
            }
        }
        out.push_str(HELP_LINE);
        out.push_str("\r\n");
        out
    }
}

const HELP_LINE: &str = "Type a number and press Enter. r = print the page again, q = quit.";
const PROMPT: &str = "> ";

/// What the user's line asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Nothing to do (an empty line, or a line that only produced a message).
    None,
    /// Activate choice `n` (1-based, already range-checked against the printed menu).
    Activate(usize),
    /// A value for the input that was being prompted.
    SetValue {
        /// The input element.
        id: NodeId,
        /// The new value (`None` = keep, `Some("")` = clear).
        value: Option<String>,
    },
    /// Print the page again.
    Redraw,
    /// End the session.
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Mode {
    Menu,
    /// Waiting for an input's value; the flag is "masked" (a password), fixed when prompted.
    Value(NodeId, bool),
}

/// The line editor and the print bookkeeping of one `A5` session.
#[derive(Debug)]
pub struct Teletype {
    line: String,
    mode: Mode,
    printed: Option<u64>,
    last_print: Option<MonoTime>,
    /// The menu of the page that is on paper right now.
    pub choices: Vec<Choice>,
    force: bool,
    greeted: bool,
    /// Last Enter character seen (CR or LF), to fold CR LF / LF CR into one Enter.
    last_eol: Option<char>,
    /// Page generation (see `EventLoop::page_gen`) of the menu on paper.
    pub printed_gen: u64,
    /// A print that was handed out but not yet confirmed by [`Teletype::commit`].
    pending: Option<Pending>,
    /// Ids of choices on paper whose element was freed while the page stayed (data-bound table
    /// rows): the arena may already have given the id to another element. Cleared by a new print.
    stale: std::collections::HashSet<NodeId>,
}

#[derive(Debug)]
struct Pending {
    fp: Option<u64>,
    now: MonoTime,
    choices: Vec<Choice>,
    gen: u64,
}

impl Default for Teletype {
    fn default() -> Self {
        Self::new()
    }
}

impl Teletype {
    /// A fresh session: the first page is printed unconditionally.
    pub fn new() -> Self {
        Self {
            line: String::new(),
            mode: Mode::Menu,
            printed: None,
            last_print: None,
            choices: Vec::new(),
            force: true,
            greeted: false,
            last_eol: None,
            printed_gen: 0,
            pending: None,
            stale: std::collections::HashSet::new(),
        }
    }

    /// Marks the choices on paper whose element is in `freed` as stale (BA-UT-04): their number
    /// must not activate whatever element takes the id next. Other choices keep working.
    pub fn forget_nodes(&mut self, freed: &std::collections::HashSet<NodeId>) {
        for c in &self.choices {
            if freed.contains(&c.id) {
                self.stale.insert(c.id);
            }
        }
    }

    /// Whether the choice with this id was freed since the menu was printed.
    pub fn is_stale(&self, id: NodeId) -> bool {
        self.stale.contains(&id)
    }

    /// Asks for the next page to be printed even if unchanged (`r`, or a stale number).
    pub fn force_reprint(&mut self) {
        self.force = true;
    }

    /// True while an input is waiting for its value.
    pub fn awaiting_value(&self) -> bool {
        matches!(self.mode, Mode::Value(..))
    }

    /// Decides whether `page` is printed now and returns the bytes if so, and **commits** it
    /// at once. `solicited` is true when a keystroke caused this render; `gen` is the page
    /// generation. The event loop uses [`Teletype::prepare_page`] + [`Teletype::commit`] so a
    /// print the sink dropped never switches the menu (A-07).
    pub fn on_page(&mut self, page: Page, now: MonoTime, solicited: bool, gen: u64) -> Option<Vec<u8>> {
        let bytes = self.prepare_page(page, now, solicited, gen);
        if bytes.is_some() {
            self.commit(true);
        }
        bytes
    }

    /// Like [`Teletype::on_page`] but nothing is adopted until [`Teletype::commit`] is called
    /// with the result of the write.
    pub fn prepare_page(&mut self, page: Page, now: MonoTime, solicited: bool, gen: u64) -> Option<Vec<u8>> {
        self.pending = None;
        let fp = page.fingerprint();
        let changed = self.printed != Some(fp) || self.printed_gen != gen;
        // A value is being typed (maybe a password): an unsolicited print would reset the
        // editor and the rest of the line would be echoed. Hold it until the value is in.
        if self.awaiting_value() && !solicited {
            return None;
        }
        if !changed && !self.force {
            if solicited {
                // The user did something and nothing visible changed: say so.
                let mut out = String::from("(page unchanged)\r\n");
                out.push_str(self.prompt());
                return Some(out.into_bytes());
            }
            return None;
        }
        if !self.force && !solicited {
            if let Some(last) = self.last_print {
                if now.as_duration().saturating_sub(last.as_duration()) < UNSOLICITED_MIN_GAP {
                    return None;
                }
            }
        }
        let mut out = String::new();
        if !self.greeted {
            out.push_str("OxiTerm line mode (dumb terminal): no colours, no cursor movement.\r\n");
        }
        out.push_str(&page.render());
        out.push_str(PROMPT);
        self.pending = Some(Pending { fp: Some(fp), now, choices: page.choices, gen });
        Some(out.into_bytes())
    }

    /// Settles the print handed out by the last [`Teletype::prepare_page`]: on success the menu,
    /// fingerprint and generation become those of the page now on paper; on a dropped write
    /// the old menu stays and the next render prints again.
    pub fn commit(&mut self, written: bool) {
        let Some(p) = self.pending.take() else { return };
        if !written {
            self.force = true;
            return;
        }
        self.greeted = true;
        // A pending value prompt belongs to the page that was on paper; a new page cancels it.
        self.mode = Mode::Menu;
        self.line.clear();
        self.printed = p.fp;
        self.printed_gen = p.gen;
        self.last_print = Some(p.now);
        self.force = false;
        self.choices = p.choices;
        self.stale.clear();
    }

    fn prompt(&self) -> &'static str {
        PROMPT
    }

    /// Feeds one typed character. Returns the bytes to echo and, on Enter, the command.
    pub fn key(&mut self, ch: char) -> (Vec<u8>, Option<Command>) {
        let cp = ch as u32;
        // CR LF, LF CR (and CR NUL) are one Enter; CR CR and LF LF are two.
        if ch == '\0' && self.last_eol == Some('\r') {
            return (Vec::new(), None);
        }
        if ch == '\r' || ch == '\n' {
            let partner = self.last_eol.take();
            if partner.is_some_and(|p| p != ch) {
                return (Vec::new(), None);
            }
            self.last_eol = Some(ch);
        } else {
            self.last_eol = None;
        }
        match ch {
            '\u{3}' | '\u{4}' => return (b"\r\n".to_vec(), Some(Command::Quit)),
            '\r' | '\n' => {
                let line = std::mem::take(&mut self.line);
                let mut out = b"\r\n".to_vec();
                let (msg, cmd) = self.submit(&line);
                out.extend_from_slice(msg.as_bytes());
                return (out, Some(cmd));
            }
            '\u{7f}' | '\u{8}' => {
                if self.line.pop().is_some() {
                    // One echoed byte per kept character, so this stays aligned (and a masked
                    // value, which echoes nothing, erases nothing).
                    if self.masked_value() {
                        return (Vec::new(), None);
                    }
                    return (b"\x08 \x08".to_vec(), None);
                }
                return (Vec::new(), None);
            }
            '\u{15}' => {
                // Ctrl-U: drop the line.
                self.line.clear();
                return (b" ^U\r\n> ".to_vec(), None);
            }
            _ => {}
        }
        // Control codes, arrows (private use), non-characters and invisible format characters
        // (bidi overrides, zero-width, line/paragraph separators, BOM) are not text.
        if ch.is_control() || is_invisible(ch) || matches!(cp, 0xE000..=0xF8FF | 0xFDD0..=0xFDEF | 0xFFFE | 0xFFFF) {
            return (Vec::new(), None);
        }
        if self.line.chars().count() >= MAX_LINE_CHARS {
            return (Vec::new(), None);
        }
        self.line.push(ch);
        // A password is not echoed back (the server never prints it); other values are,
        // folded to one printable ASCII byte (the A5 output alphabet).
        if self.masked_value() {
            return (Vec::new(), None);
        }
        (vec![ascii_char(ch) as u8], None)
    }

    fn masked_value(&self) -> bool {
        match self.mode {
            Mode::Value(_, password) => password,
            Mode::Menu => false,
        }
    }

    /// Interprets a finished line. Returns text to print (a message or a value prompt) and the
    /// command for the event loop.
    fn submit(&mut self, line: &str) -> (String, Command) {
        if let Mode::Value(id, _) = self.mode.clone() {
            self.mode = Mode::Menu;
            let t = line.trim_end_matches(['\r', '\n']);
            let value = if t.is_empty() {
                None
            } else if t == "-" {
                Some(String::new())
            } else {
                Some(t.to_string())
            };
            return (String::new(), Command::SetValue { id, value });
        }
        let t = line.trim();
        if t.is_empty() {
            return (PROMPT.to_string(), Command::None);
        }
        let lower = t.to_ascii_lowercase();
        match lower.as_str() {
            "q" | "quit" | "exit" | "bye" => return (String::new(), Command::Quit),
            "r" | "redraw" | "p" | "print" => {
                self.force = true;
                return (String::new(), Command::Redraw);
            }
            "?" | "h" | "help" => {
                return (format!("{HELP_LINE}\r\n{PROMPT}"), Command::None);
            }
            _ => {}
        }
        let digits = t.trim_start_matches('[').trim_end_matches(']');
        match digits.parse::<usize>() {
            Ok(n) if n >= 1 && n <= self.choices.len() => {
                let choice = &self.choices[n - 1];
                if let ChoiceKind::Input { password } = choice.kind {
                    self.mode = Mode::Value(choice.id, password);
                    let hint = if password {
                        "(not shown; empty line = keep)".to_string()
                    } else {
                        format!("(now \"{}\"; empty line = keep, - = clear)", short(&choice.value, 40))
                    };
                    return (format!("[{n}] {} {hint}\r\nvalue: ", choice.label), Command::Activate(n));
                }
                (String::new(), Command::Activate(n))
            }
            Ok(_) => (
                format!("No such choice. Pick 1-{}, r = redraw, q = quit.\r\n{PROMPT}", self.choices.len().max(1)),
                Command::None,
            ),
            Err(_) => (
                format!("Not understood: \"{}\". {HELP_LINE}\r\n{PROMPT}", short(&ascii(t), 40)),
                Command::None,
            ),
        }
    }

    /// The text to print after a value was applied or a command finished without a page change.
    pub fn after_message(&self, msg: &str) -> Vec<u8> {
        format!("{msg}\r\n{PROMPT}").into_bytes()
    }
}

fn short(s: &str, max: usize) -> String {
    let a = ascii(s);
    if a.chars().count() <= max {
        a
    } else {
        let mut t: String = a.chars().take(max.saturating_sub(3)).collect();
        t.push_str("...");
        t
    }
}

/// Printable-ASCII form of `s` (anything else becomes a width-preserving fallback or `?`).
pub fn ascii(s: &str) -> String {
    s.chars().map(ascii_char).collect()
}

/// Invisible or direction-changing characters that must never enter the line editor.
fn is_invisible(c: char) -> bool {
    matches!(
        c as u32,
        0x00AD | 0x061C | 0x180E | 0x200B..=0x200F | 0x2028..=0x202E | 0x2060..=0x2064 | 0x2066..=0x2069
            | 0xFEFF | 0xFFF9..=0xFFFB | 0xE0000..=0xE007F
    )
}

fn ascii_char(c: char) -> char {
    if (' '..='~').contains(&c) {
        return c;
    }
    let f = fallback_glyph_1col(c, ArchaicLevel::A4);
    if (' '..='~').contains(&f) { f } else { '?' }
}

fn node_label(doc: &THTMLDocument, id: NodeId) -> String {
    /// Text of the subtree, never entering an `<input>`: its `text` is its value, and a
    /// password (or any typed value) must not leak into a label (A-08).
    fn walk(doc: &THTMLDocument, id: NodeId, depth: u8, out: &mut String) {
        let Some(n) = doc.get_node(id) else { return };
        if n.tag == NodeTag::Input {
            return;
        }
        if let Some(t) = &n.text {
            out.push_str(t);
            out.push(' ');
        }
        if depth < 6 {
            for &c in &n.children {
                walk(doc, c, depth + 1, out);
            }
        }
    }
    let mut raw = String::new();
    walk(doc, id, 0, &mut raw);
    // Icons and emoji fold to `?` or `*`: drop such tokens when real words are there.
    let words: Vec<String> = ascii(&raw).split_whitespace().map(str::to_string).collect();
    let real: Vec<&String> = words.iter().filter(|w| w.chars().any(|c| c.is_ascii_alphanumeric())).collect();
    let collapsed: String = if real.is_empty() {
        words.join(" ")
    } else {
        real.iter().map(|w| w.as_str()).collect::<Vec<_>>().join(" ")
    };
    let collapsed = collapsed.trim().to_string();
    if !collapsed.is_empty() {
        return short(&collapsed, 48);
    }
    if let Some(n) = doc.get_node(id) {
        for cand in [&n.attrs.placeholder, &n.attrs.name, &n.attrs.alt, &n.attrs.id, &n.attrs.bind_value] {
            if let Some(c) = cand.as_deref().map(ascii).filter(|c| !c.trim().is_empty()) {
                return short(c.trim(), 48);
            }
        }
        if n.tag == NodeTag::Input {
            let password = n.attrs.input_type.as_deref() == Some("password");
            return if password { "password" } else { "input" }.to_string();
        }
        if let Some(a) = n.attrs.event_htmx.as_deref() {
            return short(a, 48);
        }
    }
    "(unnamed)".to_string()
}

fn htmx_target(doc: &THTMLDocument, id: NodeId) -> Option<String> {
    doc.get_node(id).and_then(|n| n.attrs.event_htmx.clone())
}

/// Builds the printed page from an already computed layout (at [`page_width`]).
///
/// `focusables` is the loop's focus order; it becomes the menu, in that order.
#[allow(clippy::too_many_arguments)]
pub fn build_page(
    doc: &THTMLDocument,
    layout: &LayoutResult,
    profile: &TerminalProfile,
    base_dir: Option<&Path>,
    app_base_dir: Option<&Path>,
    focusables: &[NodeId],
    state: &StateManager,
    width: u16,
) -> Page {
    let height = if layout.total_height.is_finite() {
        (layout.total_height.ceil().clamp(1.0, f32::from(MAX_PAGE_ROWS as u16 * 2))) as u16
    } else {
        1
    };
    let mut buf = CellBuffer::new(width, height);
    let mut prof = profile.clone();
    prof.apply_archaic_level(ArchaicLevel::A5);
    Renderer::render_node(doc, layout, &mut buf, &prof, base_dir, app_base_dir, 0);
    let mut buf = downgrade_buffer(&buf, ArchaicLevel::A5);
    let (ox, oy) = layout.get_centering_offset(doc, width, height);

    // Images and videos are a text label (alt text or file name), never a luminance picture.
    for (&id, rect) in &layout.nodes {
        let Some(n) = doc.get_node(id) else { continue };
        if !matches!(n.tag, NodeTag::Img | NodeTag::Video) {
            continue;
        }
        let r = rect.cells();
        let (x0, y0) = (r.x + ox, r.y + oy);
        for y in y0..y0.saturating_add(r.height).min(height) {
            for x in x0..x0.saturating_add(r.width).min(width) {
                buf.set(x, y, Cell { ch: ' ', ..Default::default() });
            }
        }
        if y0 < height && r.width > 0 {
            let is_canvas = n.attrs.src.as_deref() == Some(oxiterm_proto::dom::CANVAS_SRC);
            let what = if is_canvas { "canvas" } else if n.tag == NodeTag::Img { "image" } else { "video" };
            let name = n
                .attrs
                .alt
                .as_deref()
                .or(n.attrs.src.as_deref().and_then(|s| Path::new(s).file_name().and_then(|f| f.to_str())))
                .unwrap_or("");
            let name = if is_canvas && n.attrs.alt.is_none() { "drawing" } else { name };
            let mut text = ascii(&format!("[{what}: {name}]"));
            if text.chars().count() > usize::from(r.width) && r.width > 4 {
                text = text.chars().take(usize::from(r.width) - 2).collect::<String>() + "~]";
            }
            for (i, ch) in text.chars().take(usize::from(r.width)).enumerate() {
                buf.set(x0 + i as u16, y0, Cell { ch, ..Default::default() });
            }
        }
    }

    // Choices: the focus order, de-duplicated, capped.
    let mut choices = Vec::new();
    let mut rects = Vec::new();
    for &id in focusables {
        if choices.len() >= MAX_CHOICES {
            break;
        }
        let Some(n) = doc.get_node(id) else { continue };
        let kind = match n.tag {
            NodeTag::Input => ChoiceKind::Input { password: n.attrs.input_type.as_deref() == Some("password") },
            NodeTag::Button => ChoiceKind::Button,
            _ => match htmx_target(doc, id) {
                Some(t) if t.ends_with(".thtml") || t.starts_with("open:") => ChoiceKind::Link,
                _ => ChoiceKind::Action,
            },
        };
        let value = match (&kind, n.attrs.bind_value.as_deref().and_then(|k| state.get(k))) {
            (ChoiceKind::Input { password: false }, Some(StateValue::Str(s))) => short(s, 60),
            _ => String::new(),
        };
        choices.push(Choice { id, kind, label: node_label(doc, id), value });
        rects.push(layout.nodes.get(&id).map(|r| r.cells()));
    }

    // Inline markers `[n]`: written only over blank cells, inside the element (not on its
    // frame) or just left of it, so no page text is ever overwritten.
    for (i, rect) in rects.iter().enumerate() {
        let Some(r) = rect else { continue };
        let tag: Vec<char> = format!("[{}]", i + 1).chars().collect();
        let (x0, y0) = (r.x + ox, r.y + oy);
        let blank = |buf: &CellBuffer, x: u16, y: u16| {
            x < buf.width && y < buf.height && buf.cells[usize::from(y) * usize::from(buf.width) + usize::from(x)].ch == ' '
        };
        let mut placed = false;
        'rows: for y in y0..y0.saturating_add(r.height.max(1)).min(height) {
            // Inside, one column in from the left edge.
            let start = x0 + 1;
            if r.width as usize >= tag.len() + 2
                && (0..tag.len() as u16).all(|k| blank(&buf, start + k, y))
            {
                for (k, &c) in tag.iter().enumerate() {
                    buf.set(start + k as u16, y, Cell { ch: c, ..Default::default() });
                }
                placed = true;
                break 'rows;
            }
        }
        if !placed && x0 as usize > tag.len() {
            let y = y0.min(height.saturating_sub(1));
            let start = x0 - tag.len() as u16 - 1;
            if (0..=tag.len() as u16).all(|k| blank(&buf, start + k, y)) {
                for (k, &c) in tag.iter().enumerate() {
                    buf.set(start + k as u16, y, Cell { ch: c, ..Default::default() });
                }
            }
        }
    }

    Page { lines: grid_to_lines(&buf), choices }
}

/// Rows of a cell grid as printable lines: trailing blanks trimmed, runs of blank lines folded
/// into one, leading and trailing blank lines dropped, at most [`MAX_PAGE_ROWS`] rows.
pub fn grid_to_lines(buf: &CellBuffer) -> Vec<String> {
    let w = usize::from(buf.width);
    let mut lines: Vec<String> = Vec::new();
    for y in 0..usize::from(buf.height) {
        let row = &buf.cells[y * w..(y + 1) * w];
        let line: String = row.iter().filter(|c| !c.skip).map(|c| ascii_char(c.ch)).collect();
        let line = line.trim_end().to_string();
        if line.is_empty() && lines.last().map_or(true, |l| l.is_empty()) {
            continue;
        }
        lines.push(line);
        if lines.len() >= MAX_PAGE_ROWS {
            break;
        }
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(id: u32, kind: ChoiceKind, label: &str) -> Choice {
        Choice { id: NodeId(id), kind, label: label.to_string(), value: String::new() }
    }

    fn page(body: &str, choices: Vec<Choice>) -> Page {
        Page { lines: body.lines().map(str::to_string).collect(), choices }
    }

    fn type_line(t: &mut Teletype, s: &str) -> (Vec<u8>, Option<Command>) {
        let mut out = Vec::new();
        let mut cmd = None;
        for c in s.chars().chain(std::iter::once('\r')) {
            let (b, c2) = t.key(c);
            out.extend(b);
            if c2.is_some() {
                cmd = c2;
            }
        }
        (out, cmd)
    }

    fn only_plain(bytes: &[u8]) -> bool {
        bytes.iter().all(|&b| b == b'\r' || b == b'\n' || b == 8 || (0x20..0x7f).contains(&b))
    }

    #[test]
    fn prints_once_then_only_on_change_and_rate_limits_pushes() {
        let mut t = Teletype::new();
        let p = page("Hello", vec![choice(1, ChoiceKind::Button, "Go")]);
        let first = t.on_page(p.clone(), MonoTime::from_millis(0), false, 1).expect("first page prints");
        let s = String::from_utf8(first).unwrap();
        assert!(s.contains("Hello") && s.contains(" [1] button: Go") && s.ends_with("> "), "{s:?}");
        assert!(only_plain(s.as_bytes()), "{s:?}");
        // Same page, unsolicited: nothing. Solicited: an explicit note, not a second print.
        assert!(t.on_page(p.clone(), MonoTime::from_millis(100), false, 1).is_none());
        let note = String::from_utf8(t.on_page(p.clone(), MonoTime::from_millis(100), true, 1).unwrap()).unwrap();
        assert!(note.starts_with("(page unchanged)"), "{note:?}");
        // A push changes the page: held back inside the gap, printed after it.
        let q = page("Hello again", vec![choice(1, ChoiceKind::Button, "Go")]);
        assert!(t.on_page(q.clone(), MonoTime::from_millis(500), false, 1).is_none());
        assert!(t.on_page(q.clone(), MonoTime::from_millis(2500), false, 1).is_some());
        // A change caused by the user prints at once.
        let r = page("Hello third", vec![]);
        assert!(t.on_page(r, MonoTime::from_millis(2600), true, 1).is_some());
    }

    #[test]
    fn numbers_activate_and_bad_lines_are_explained() {
        let mut t = Teletype::new();
        let p = page("x", vec![choice(7, ChoiceKind::Button, "A"), choice(9, ChoiceKind::Action, "B")]);
        t.on_page(p, MonoTime::from_millis(0), false, 1).unwrap();
        assert_eq!(type_line(&mut t, "2").1, Some(Command::Activate(2)));
        assert_eq!(type_line(&mut t, "[1]").1, Some(Command::Activate(1)));
        let (out, cmd) = type_line(&mut t, "5");
        assert_eq!(cmd, Some(Command::None));
        assert!(String::from_utf8(out).unwrap().contains("No such choice. Pick 1-2"));
        assert_eq!(type_line(&mut t, "0").1, Some(Command::None));
        assert_eq!(type_line(&mut t, "abc\u{1}").1, Some(Command::None));
        assert_eq!(type_line(&mut t, "").1, Some(Command::None));
        assert_eq!(type_line(&mut t, "r").1, Some(Command::Redraw));
        assert_eq!(type_line(&mut t, "Q").1, Some(Command::Quit));
        assert_eq!(t.key('\u{3}').1, Some(Command::Quit));
    }

    #[test]
    fn input_prompts_for_a_value_and_password_is_not_echoed() {
        let mut t = Teletype::new();
        let p = page(
            "form",
            vec![choice(3, ChoiceKind::Input { password: false }, "Name"), choice(4, ChoiceKind::Input { password: true }, "PIN")],
        );
        t.on_page(p, MonoTime::from_millis(0), false, 1).unwrap();
        let (out, cmd) = type_line(&mut t, "1");
        assert_eq!(cmd, Some(Command::Activate(1)));
        assert!(String::from_utf8(out).unwrap().contains("value: "));
        assert!(t.awaiting_value());
        // Backspace edits the line; the echo is "\b \b".
        let (e, _) = t.key('x');
        assert_eq!(e, b"x");
        assert_eq!(t.key('\u{7f}').0, b"\x08 \x08");
        let (_, cmd) = type_line(&mut t, "Ann");
        assert_eq!(cmd, Some(Command::SetValue { id: NodeId(3), value: Some("Ann".into()) }));
        // Clear and keep.
        type_line(&mut t, "1");
        assert_eq!(type_line(&mut t, "-").1, Some(Command::SetValue { id: NodeId(3), value: Some(String::new()) }));
        type_line(&mut t, "1");
        assert_eq!(type_line(&mut t, "").1, Some(Command::SetValue { id: NodeId(3), value: None }));
        // Password: typed characters produce no echo at all.
        type_line(&mut t, "2");
        let (e1, _) = t.key('9');
        assert!(e1.is_empty());
        let (_, cmd) = t.key('\r');
        assert_eq!(cmd, Some(Command::SetValue { id: NodeId(4), value: Some("9".into()) }));
    }

    #[test]
    fn hostile_text_never_reaches_the_wire() {
        let hostile = ascii("a\u{1b}[31mb\u{7}\u{0}\u{9b}c");
        assert!(hostile.chars().all(|c| (' '..='~').contains(&c)) && !hostile.contains('\u{1b}'), "{hostile:?}");
        let mut t = Teletype::new();
        // Escape bytes typed by the client are ignored by the line editor.
        for c in ['\u{1b}', '\u{7}', '\u{F700}', '\u{E000}'] {
            assert!(t.key(c).0.is_empty());
        }
        let lines = grid_to_lines(&{
            let mut b = CellBuffer::new(8, 2);
            b.set(0, 0, Cell { ch: '\u{1b}', ..Default::default() });
            b.set(1, 0, Cell { ch: '\u{9b}', ..Default::default() });
            b
        });
        assert!(lines.iter().all(|l| l.chars().all(|c| (' '..='~').contains(&c))), "{lines:?}");
        // A line is capped.
        for _ in 0..(MAX_LINE_CHARS + 50) {
            t.key('a');
        }
        assert_eq!(t.line.chars().count(), MAX_LINE_CHARS);
    }

    #[test]
    fn crlf_is_one_enter_and_echo_is_ascii() {
        let mut t = Teletype::new();
        t.on_page(page("x", vec![choice(7, ChoiceKind::Button, "A")]), MonoTime::from_millis(0), false, 1).unwrap();
        t.key('1');
        assert!(t.key('\r').1.is_some());
        assert!(t.key('\n').1.is_none(), "LF after CR is swallowed");
        assert!(t.key('\n').1.is_some() && t.key('\r').1.is_none(), "LF CR is one Enter");
        assert!(t.key('\r').1.is_some() && t.key('\0').0.is_empty());
        assert!(t.key('\r').1.is_some() && t.key('\r').1.is_some(), "CR CR is two");
        for c in ['\u{e9}', '\u{202e}', '\u{2028}', '\u{feff}', '\u{1f600}'] {
            assert!(only_plain(&t.key(c).0), "{c:?}");
        }
        assert_eq!(t.line.chars().count(), 2, "invisible characters never enter the line");
    }

    #[test]
    fn unsolicited_print_waits_while_a_value_is_typed_and_dropped_print_keeps_menu() {
        let mut t = Teletype::new();
        let p = page("form", vec![choice(4, ChoiceKind::Input { password: true }, "password")]);
        t.on_page(p, MonoTime::from_millis(0), false, 1).unwrap();
        type_line(&mut t, "1");
        t.key('s');
        let q = page("pushed", vec![choice(9, ChoiceKind::Button, "Evil")]);
        assert!(t.on_page(q.clone(), MonoTime::from_millis(9000), false, 1).is_none(), "held while typing");
        assert!(t.key('e').0.is_empty(), "still masked");
        // A dropped print leaves the old menu.
        type_line(&mut t, "");
        let bytes = t.prepare_page(q, MonoTime::from_millis(9500), true, 2).unwrap();
        assert!(!bytes.is_empty());
        t.commit(false);
        assert_eq!(t.choices[0].id, NodeId(4));
        assert_eq!(t.printed_gen, 1);
    }

    #[test]
    fn page_width_and_folding() {
        assert_eq!(page_width(0), 72);
        assert_eq!(page_width(31), 72);
        assert_eq!(page_width(80), 80);
        assert_eq!(page_width(500), 132);
        let mut b = CellBuffer::new(6, 6);
        b.set(0, 1, Cell { ch: 'x', ..Default::default() });
        b.set(0, 4, Cell { ch: 'y', ..Default::default() });
        // Leading blanks dropped, a blank run folded to one line, trailing dropped.
        assert_eq!(grid_to_lines(&b), vec!["x".to_string(), String::new(), "y".to_string()]);
    }
}
