//! THTML template markup language parser.
//!
//! Parses custom THTML templates into a DOM tree [`THTMLDocument`]. Sanitizes raw styles
//! and event attributes defensively to protect against injection and cross-site scripting (XSS) attacks.

use crate::document::{ScriptTag, THTMLDocument};
use oxiterm_proto::dom::{Node, NodeId, NodeTag, NodeAttributes, TableRole};
use anyhow::{Result, anyhow};
use nom::{
    bytes::complete::{tag, take_until, take_while1},
    character::complete::{multispace0, multispace1, char as nom_char},
    sequence::{delimited, tuple},
    IResult,
    branch::alt,
    combinator::{map, opt, recognize},
    multi::many0,
    error::{context, VerboseError, VerboseErrorKind},
};
use regex::Regex;
use std::sync::OnceLock;

static ANSI_REGEX: OnceLock<Regex> = OnceLock::new();

/// Strips raw ANSI escape sequences from input strings to prevent visual styling injection.
pub fn sanitize_style_raw(input: &str) -> String {
    let re = ANSI_REGEX.get_or_init(|| {
        Regex::new(r"[\u001b\u009b][\[()#;?]*(?:[0-9]{1,4}(?:;[0-9]{0,4})*)?[0-9A-ORZcf-nqry=><]").unwrap()
    });
    re.replace_all(input, "").to_string()
}

/// Sanitizes attribute values of `event-htmx` and related event triggers.
///
/// Permits only URL-safe alphanumeric and symbol characters to block arbitrary scripting/command execution
/// inside the terminal event hooks. Strips parentheses, quotation marks, and backslashes.
pub fn sanitize_htmx_value(input: &str) -> String {
    input
        .chars()
        .filter(|&c| {
            !c.is_control() && !matches!(c, '(' | ')' | '\'' | '"' | '<' | '>' | '\\' | '`')
        })
        .collect()
}

/// Decodes basic HTML entities like `&lt;`, `&gt;`, `&quot;`, `&apos;`, and `&amp;`.
pub fn decode_entities(input: &str) -> String {
    input
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Extracts CSS blocks inside `<style>...</style>` tags from THTML markup.
///
/// Returns the cleaned THTML body alongside the combined CSS stylesheet content.
pub fn extract_style_block(html: &str) -> (String, String) {
    let re = regex::Regex::new(r"(?is)<style\b[^>]*>(.*?)</style>").unwrap();
    let mut style_content = String::new();
    
    for cap in re.captures_iter(html) {
        if let Some(m) = cap.get(1) {
            if !style_content.is_empty() {
                style_content.push('\n');
            }
            style_content.push_str(m.as_str());
        }
    }
    
    let cleaned_html = re.replace_all(html, "").to_string();
    (cleaned_html, style_content)
}

/// Extracts `<script ...>` tags from THTML markup before node parsing.
///
/// Supports self-closing `<script lang="oxs" src="..." />` and paired
/// `<script lang="oxs">...</script>` blocks while ignoring HTML comments.
/// The body of an inline `<script>` is scanned using OxiScript string/comment/template rules so
/// `"</script>"` inside a string literal or comment does not terminate the tag early and script
/// source can never spill into the THTML node tree.
pub fn extract_script_blocks(html: &str) -> Result<(String, Vec<ScriptTag>)> {
    let mut cleaned = String::with_capacity(html.len());
    let mut scripts = Vec::new();
    let lower = html.to_ascii_lowercase();
    let mut i = 0usize;

    while i < html.len() {
        if html[i..].starts_with("<!--") {
            if let Some(end_rel) = html[i..].find("-->") {
                let end = i + end_rel + 3;
                cleaned.push_str(&html[i..end]);
                i = end;
                continue;
            }
        }
        if lower[i..].starts_with("<script") {
            let after_name = i + "<script".len();
            let boundary_ok = html.as_bytes().get(after_name).is_none_or(|b| {
                b.is_ascii_whitespace() || *b == b'>' || *b == b'/'
            });
            if boundary_ok {
                let (tag_end, self_closing) = find_tag_close(html, after_name)
                    .ok_or_else(|| anyhow!("unclosed <script> opening tag"))?;
                let attr_slice = &html[after_name..tag_end - usize::from(self_closing) - 1];
                let parsed = if self_closing {
                    parse_script_tag(attr_slice, None)?
                } else {
                    let (body_end, after_close) = find_script_close(html, tag_end)
                        .ok_or_else(|| anyhow!("unclosed <script> block (missing </script>)"))?;
                    let body = &html[tag_end..body_end];
                    let script = parse_script_tag(attr_slice, Some(body))?;
                    i = after_close;
                    scripts.push(script);
                    continue;
                };
                scripts.push(parsed);
                i = tag_end;
                continue;
            }
        }
        let ch = html[i..].chars().next().unwrap();
        cleaned.push(ch);
        i += ch.len_utf8();
    }

    Ok((cleaned, scripts))
}

/// Scans an inline `<script>` body starting at `start` using OxiScript's lexical rules for
/// strings, template literals (`${...}`), line comments, and block comments so `</script>` inside
/// a literal or comment cannot terminate the script early. Returns `(body_end, after_close_gt)`.
fn find_script_close(html: &str, start: usize) -> Option<(usize, usize)> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Brace {
        Plain,
        Template,
    }
    fn scan_quoted(b: &[u8], mut i: usize, quote: u8) -> usize {
        i += 1;
        while i < b.len() {
            if b[i] == b'\\' && i + 1 < b.len() {
                i += 2;
                continue;
            }
            if b[i] == quote {
                return i + 1;
            }
            i += 1;
        }
        b.len()
    }
    fn scan_template_text(b: &[u8], mut i: usize, braces: &mut Vec<Brace>) -> usize {
        while i < b.len() {
            if b[i] == b'\\' && i + 1 < b.len() {
                i += 2;
                continue;
            }
            if b[i] == b'`' {
                return i + 1;
            }
            if b[i] == b'$' && i + 1 < b.len() && b[i + 1] == b'{' {
                braces.push(Brace::Template);
                return i + 2;
            }
            i += 1;
        }
        b.len()
    }

    let b = html.as_bytes();
    let n = b.len();
    let mut i = start;
    let mut braces: Vec<Brace> = Vec::new();
    while i < n {
        match b[i] {
            b'"' | b'\'' => {
                i = scan_quoted(b, i, b[i]);
            }
            b'`' => {
                i = scan_template_text(b, i + 1, &mut braces);
            }
            b'/' if i + 1 < n && b[i + 1] == b'/' => {
                i += 2;
                while i < n && b[i] != b'\n' && b[i] != b'\r' {
                    i += 1;
                }
            }
            b'/' if i + 1 < n && b[i + 1] == b'*' => {
                i += 2;
                let mut closed = false;
                while i + 1 < n {
                    if b[i] == b'*' && b[i + 1] == b'/' {
                        i += 2;
                        closed = true;
                        break;
                    }
                    i += 1;
                }
                if !closed {
                    return None;
                }
            }
            b'{' if !braces.is_empty() => {
                braces.push(Brace::Plain);
                i += 1;
            }
            b'}' if !braces.is_empty() => {
                if braces.pop() == Some(Brace::Template) {
                    i = scan_template_text(b, i + 1, &mut braces);
                } else {
                    i += 1;
                }
            }
            b'<' if i + 8 <= n && b[i..i + 8].eq_ignore_ascii_case(b"</script") => {
                let after = i + 8;
                let boundary = b.get(after).is_some_and(|c| c.is_ascii_whitespace() || *c == b'>');
                if boundary {
                    let mut gt = after;
                    while gt < n && b[gt].is_ascii_whitespace() {
                        gt += 1;
                    }
                    if b.get(gt) == Some(&b'>') {
                        return Some((i, gt + 1));
                    }
                    return None;
                }
                i += 1;
            }
            _ => {
                i += 1;
            }
        }
    }
    None
}

fn find_tag_close(html: &str, start: usize) -> Option<(usize, bool)> {
    let bytes = html.as_bytes();
    let mut quote: Option<u8> = None;
    let mut idx = start;
    while idx < bytes.len() {
        let b = bytes[idx];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => {
                let prev = idx.checked_sub(1).and_then(|p| bytes.get(p).copied());
                return Some((idx + 1, prev == Some(b'/')));
            }
            None => {}
        }
        idx += 1;
    }
    None
}

fn parse_script_attrs(raw: &str) -> Result<Vec<(String, String)>> {
    let mut out = Vec::new();
    let mut s = raw.trim();
    while !s.is_empty() {
        let name_end = s
            .find(|c: char| c.is_ascii_whitespace() || c == '=')
            .unwrap_or(s.len());
        let name = s[..name_end].trim().to_ascii_lowercase();
        if name.is_empty() {
            return Err(anyhow!("invalid attribute in <script> tag"));
        }
        s = s[name_end..].trim_start();
        if !s.starts_with('=') {
            return Err(anyhow!("<script> attribute `{name}` requires a value"));
        }
        s = s[1..].trim_start();
        let quote = s
            .chars()
            .next()
            .filter(|&c| c == '"' || c == '\'')
            .ok_or_else(|| anyhow!("<script> attribute `{name}` value must be quoted"))?;
        s = &s[quote.len_utf8()..];
        let val_end = s
            .find(quote)
            .ok_or_else(|| anyhow!("unterminated quote in <script> attribute `{name}`"))?;
        let val = &s[..val_end];
        out.push((name, decode_entities(val)));
        s = s[val_end + quote.len_utf8()..].trim_start();
    }
    Ok(out)
}

fn parse_script_tag(attr_slice: &str, body: Option<&str>) -> Result<ScriptTag> {
    let attrs = parse_script_attrs(attr_slice)?;
    let mut lang: Option<String> = None;
    let mut src: Option<String> = None;
    let mut caps: Option<Vec<String>> = None;
    let mut state_keys: Option<Vec<String>> = None;
    let mut http_hosts: Option<Vec<String>> = None;
    let mut rust: Option<Vec<String>> = None;

    for (k, v) in attrs {
        match k.as_str() {
            "lang" => lang = Some(v),
            "src" => src = Some(v),
            "caps" | "allow" => {
                let list = v
                    .split(',')
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty())
                    .collect();
                caps = Some(list);
            }
            "state-keys" | "keys" => {
                let list = v
                    .split(',')
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty())
                    .collect();
                state_keys = Some(list);
            }
            "http-hosts" | "hosts" => {
                let list = v
                    .split(',')
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty())
                    .collect();
                http_hosts = Some(list);
            }
            "rust" => {
                let list: Vec<String> = v
                    .split(',')
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty())
                    .collect();
                // the same rule as `oxi.toml` `[rust] crates` (BAD ACTOR 8.N slice 2, N2-03): a crate name, nothing
                // that could blur the compile cache key or the log line (NUL, comma, control characters)
                if let Some(bad) = list.iter().find(|c| {
                    let c = c.strip_prefix("rust:").unwrap_or(c);
                    c.is_empty() || c.len() > 128 || !c.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'/'))
                }) {
                    return Err(anyhow!("<script> attribute `rust`: {bad:?} is not a crate name (letters, digits, _ - . /)"));
                }
                rust = Some(list);
            }
            other => {
                return Err(anyhow!("unknown attribute `{other}` on <script> tag"));
            }
        }
    }

    let lang = lang.ok_or_else(|| anyhow!("<script> tag requires lang=\"oxs\""))?;
    if lang != "oxs" {
        return Err(anyhow!(
            "unsupported <script lang=\"{lang}\">; only lang=\"oxs\" is supported"
        ));
    }

    let src = src.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let inline = body.and_then(|b| (!b.trim().is_empty()).then(|| b.to_string()));
    match (&src, &inline) {
        (Some(_), Some(_)) => {
            return Err(anyhow!(
                "<script lang=\"oxs\"> cannot specify both src and inline source"
            ));
        }
        (None, None) => {
            return Err(anyhow!(
                "<script lang=\"oxs\"> requires either src=\"...\" or inline source"
            ));
        }
        _ => {}
    }

    Ok(ScriptTag {
        lang,
        src,
        inline,
        caps,
        state_keys,
        http_hosts,
        rust,
    })
}

/// Parser for the THTML markup dialect.
pub struct THTMLParser;

/// Deepest element nesting the parser accepts. The parser, the table lowering, the cascade and the
/// layout all recurse over the tree, so an unbounded depth can exhaust a thread stack. 128 is far
/// above the pages in this repository (the deepest nests 8 levels) and still parses, lays out and
/// renders in a debug build on a 2 MiB stack (a limit of 256 did not).
pub const MAX_NESTING_DEPTH: u32 = 128;

thread_local! {
    static NESTING_DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static NESTING_EXCEEDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Counts the open elements of the current parse; `enter` refuses level `MAX_NESTING_DEPTH + 1`.
struct DepthGuard;

impl DepthGuard {
    fn enter() -> Option<Self> {
        NESTING_DEPTH.with(|d| {
            if d.get() >= MAX_NESTING_DEPTH {
                NESTING_EXCEEDED.with(|f| f.set(true));
                None
            } else {
                d.set(d.get() + 1);
                Some(DepthGuard)
            }
        })
    }
}

impl Drop for DepthGuard {
    fn drop(&mut self) {
        NESTING_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

type ParseResult<'a, T> = IResult<&'a str, T, VerboseError<&'a str>>;

/// Marks an author-written `src="canvas:"` (any case) until validation refuses the page.
const RESERVED_CANVAS_SRC: &str = "\u{0}reserved:canvas:";

impl THTMLParser {
    /// Parses a THTML string template into a DOM [`THTMLDocument`] structure.
    ///
    /// # Errors
    ///
    /// Returns a verbose error if the template contains unmatched tags or invalid grammar.
    pub fn parse(input: &str) -> Result<THTMLDocument> {
        Self::parse_with_mode(input, oxiterm_proto::style::RenderMode::Tui)
    }

    /// Parses a THTML template, applying only the `@media (render: ...)` rules that match `mode`.
    ///
    /// # Errors
    ///
    /// Same as [`THTMLParser::parse`].
    pub fn parse_with_mode(input: &str, mode: oxiterm_proto::style::RenderMode) -> Result<THTMLDocument> {
        let (without_scripts, scripts) = extract_script_blocks(input)?;
        let (cleaned_html, style_content) = extract_style_block(&without_scripts);
        let mut doc = THTMLDocument::new();
        for script in scripts {
            doc.push_script(script);
        }
        
        NESTING_EXCEEDED.with(|f| f.set(false));
        let parsed = Self::parse_nodes(&cleaned_html);
        if NESTING_EXCEEDED.with(|f| f.replace(false)) {
            return Err(anyhow!("THTML Parse Error: elements are nested more than {MAX_NESTING_DEPTH} levels deep"));
        }
        let (_, nodes) = parsed
            .map_err(|e| anyhow!("THTML Parse Error at: {}", match e {
                nom::Err::Error(ve) | nom::Err::Failure(ve) => {
                    let mut err_msg = String::new();
                    for (i, (substring, kind)) in ve.errors.iter().enumerate() {
                        let line = substring.lines().next().unwrap_or("");
                        err_msg.push_str(&format!("  {}: {:?} near \"{}\"\n", i, kind, line.chars().take(20).collect::<String>()));
                    }
                    err_msg
                }
                _ => format!("{:?}", e),
            }))?;
        
        let mut nodes = nodes;
        lower_tables(&mut nodes, false)?;
        let root_id = doc.root;
        for node in nodes {
            Self::insert_node_recursive(&mut doc, root_id, node)?;
        }
        
        // Inline styles are deferred to the cascade processor apply_styles to ensure
        // correct specificity resolution and styling hierarchy.
        let stylesheet = crate::parser::tcss::parse_tcss(&style_content).unwrap_or_default();
        crate::parser::tcss::apply_styles_for_mode(&mut doc, &stylesheet, mode);
        doc.arena.set_styles(crate::arena::ArenaStyles { sheet: stylesheet, mode });
        
        Self::default_canvas_boxes(&mut doc);
        Self::default_chart_boxes(&mut doc);
        Self::validate_media_nodes(&doc)?;

        Ok(doc)
    }

    fn insert_node_recursive(doc: &mut THTMLDocument, parent_id: NodeId, parsed: ParsedNode) -> Result<()> {
        let mut node = Node::new(parsed.tag);
        node.attrs = parsed.attrs;
        node.text = parsed.text.map(|t| decode_entities(&t));
        
        let node_id = doc.arena.alloc(node);
        doc.append_child(parent_id, node_id)?;
        
        for child in parsed.children {
            Self::insert_node_recursive(doc, node_id, child)?;
        }
        
        Ok(())
    }

    /// A `<canvas>` without a TCSS size gets a cell box from its pixel size: one column per 4
    /// pixels (8..=64), rows at half that ratio (a half-block cell is 1 x 2 pixels).
    fn default_canvas_boxes(doc: &mut THTMLDocument) {
        for (_id, node) in doc.arena.iter_mut() {
            if node.tag != NodeTag::Img || node.attrs.src.as_deref() != Some(oxiterm_proto::dom::CANVAS_SRC) {
                continue;
            }
            let (pw, ph) = oxiterm_proto::dom::canvas_px(node.attrs.px_width, node.attrs.px_height);
            let cols = (pw / 4).clamp(8, 64);
            let rows = ((cols * ph).div_ceil(pw * 2)).clamp(1, 64);
            if node.style.width.is_none_or(|w| w <= 0.0) {
                node.style.width = Some(cols as f32);
            }
            if node.style.height.is_none_or(|h| h <= 0.0) {
                node.style.height = Some(rows as f32);
            }
        }
    }

    /// A `<chart>` without a TCSS size gets the default box of its kind (spec section 3.3): bars and
    /// lines `DEFAULT_ROWS` rows, a sparkline one row and as many columns as it has static points.
    /// The width of a bar or line chart is left to the layout (it fills a column container).
    fn default_chart_boxes(doc: &mut THTMLDocument) {
        for (_id, node) in doc.arena.iter_mut() {
            let Some(spec) = node.attrs.chart.as_deref() else { continue };
            let (w, h) = crate::chart::default_size(spec);
            if spec.kind == oxiterm_proto::dom::ChartKind::Spark || node.style.height.is_none_or(|v| v <= 0.0) {
                node.style.height = Some(if spec.kind == oxiterm_proto::dom::ChartKind::Spark { 1.0 } else { h });
            }
            if node.style.width.is_none_or(|v| v <= 0.0) {
                if let Some(w) = w {
                    node.style.width = Some(w);
                }
            }
        }
    }

    fn validate_media_nodes(doc: &THTMLDocument) -> Result<()> {
        if doc.arena.iter().any(|(_, n)| n.attrs.src.as_deref() == Some(RESERVED_CANVAS_SRC)) {
            return Err(anyhow::anyhow!("THTML Validation Error: `canvas:` is a reserved src scheme; use the <canvas> element"));
        }
        let canvases = doc.arena.iter().filter(|(_, n)| n.tag == NodeTag::Img && n.attrs.src.as_deref() == Some(oxiterm_proto::dom::CANVAS_SRC)).count();
        if canvases > 1 {
            return Err(anyhow::anyhow!("THTML Validation Error: at most one <canvas> per page (the page script has one canvas)"));
        }
        for (_node_id, node) in doc.arena.iter() {
            if node.tag == NodeTag::Diagram {
                let src_opt = node.attrs.src.as_deref().filter(|s| !s.trim().is_empty());
                let alt_opt = node.attrs.alt.as_deref().filter(|s| !s.trim().is_empty());
                let has_width = node.style.width.map_or(false, |w| w > 0.0);
                let has_height = node.style.height.map_or(false, |h| h > 0.0);

                if src_opt.is_none() || alt_opt.is_none() || !has_width || !has_height {
                    let mut missing_list = Vec::new();
                    if src_opt.is_none() { missing_list.push("src"); }
                    if alt_opt.is_none() { missing_list.push("alt"); }
                    if !has_width { missing_list.push("width"); }
                    if !has_height { missing_list.push("height"); }

                    let missing_str = missing_list.join(", ");
                    return Err(anyhow::anyhow!(
                        "THTML Validation Error: <diagram> requires explicit attributes.\nMissing: {}",
                        missing_str
                    ));
                }

                if let Some(ref p) = node.attrs.preview {
                    if p != "minimap" && p != "fit" && p != "crop" {
                        return Err(anyhow::anyhow!(
                            "THTML Validation Error: <diagram> preview attribute value '{}' is unrecognized. Must be one of: minimap, fit, crop",
                            p
                        ));
                    }
                }

                if node.attrs.preview_anchor.is_some() {
                    let p = node.attrs.preview.as_deref().unwrap_or("minimap");
                    if p != "crop" {
                        return Err(anyhow::anyhow!(
                            "THTML Validation Error: <diagram> preview-anchor attribute is allowed only when preview=\"crop\""
                        ));
                    }
                }
            } else if node.tag == NodeTag::Img || node.tag == NodeTag::Video {
                let tag_str = if node.tag == NodeTag::Img { "img" } else { "video" };
                
                let src_opt = node.attrs.src.as_deref().filter(|s| !s.trim().is_empty());
                let has_width = node.style.width.map_or(false, |w| w > 0.0);
                let has_height = node.style.height.map_or(false, |h| h > 0.0);

                if src_opt.is_none() || !has_width || !has_height {
                    let src_str = src_opt.unwrap_or("");
                    let mut missing_list = Vec::new();
                    let mut present_list = Vec::new();

                    if src_opt.is_none() {
                        missing_list.push("src");
                    } else {
                        present_list.push(format!("src=\"{}\"", src_str));
                    }

                    if !has_width {
                        missing_list.push("width");
                    } else if let Some(w) = node.style.width {
                        present_list.push(format!("width={}", w));
                    }

                    if !has_height {
                        missing_list.push("height");
                    } else if let Some(h) = node.style.height {
                        present_list.push(format!("height={}", h));
                    }

                    let elem_display = if src_str.is_empty() {
                        format!("<{}>", tag_str)
                    } else {
                        format!("<{} src=\"{}\">", tag_str, src_str)
                    };

                    let missing_str = missing_list.join(", ");
                    let present_str = if present_list.is_empty() {
                        "none".to_string()
                    } else {
                        present_list.join(", ")
                    };

                    let sample_src = if src_str.is_empty() { "assets/mascot.svg" } else { src_str };

                    let err_msg = format!(
                        "THTML Validation Error: <{}> requires explicit dimensions.\n\n  Element:  {}\n  Missing:  {}\n  Present:  {}\n\n  Why:      Images have no intrinsic size in OxiTerm — the engine cannot\n            know the file's dimensions before loading it, so width and\n            height must be declared by the author. Without them the element\n            collapses to zero size and renders nothing.\n\n  Fix:      Add the missing dimension, e.g.:\n              <{} src=\"{}\" style=\"width: 18; height: 9;\" />\n            or via a TCSS class:\n              .mascot {{ width: 18; height: 9; }}",
                        tag_str,
                        elem_display,
                        missing_str,
                        present_str,
                        tag_str,
                        sample_src
                    );

                    return Err(anyhow::anyhow!(err_msg));
                }
            }
        }
        Ok(())
    }

    fn parse_nodes(input: &str) -> ParseResult<'_, Vec<ParsedNode>> {
        many0(alt((
            map(Self::parse_element, Some),
            map(Self::parse_comment, |_| None),
            map(multispace1, |_| None),
        )))(input).map(|(i, v)| (i, v.into_iter().flatten().collect()))
    }

    fn parse_comment(input: &str) -> ParseResult<'_, ()> {
        let (input, _) = tag("<!--")(input)?;
        let (input, _) = take_until("-->")(input)?;
        let (input, _) = tag("-->")(input)?;
        Ok((input, ()))
    }

    fn parse_element(input: &str) -> ParseResult<'_, ParsedNode> {
        let Some(_depth) = DepthGuard::enter() else {
            // Markup nested deeper than `MAX_NESTING_DEPTH` is refused as a whole page. The flag is
            // checked after the parse, because a failing child is otherwise read as text by its parent.
            return Err(nom::Err::Failure(VerboseError {
                errors: vec![(input, VerboseErrorKind::Context("elements nested too deeply"))],
            }));
        };
        Self::parse_element_at_depth(input)
    }

    fn parse_element_at_depth(input: &str) -> ParseResult<'_, ParsedNode> {
        let (input, _) = multispace0(input)?;
        let (input, _) = context("Opening bracket", nom_char('<'))(input)?;
        // `<canvas>` (host:canvas@1) is an `<img>` whose source is the reserved `canvas:` scheme: it
        // lays out and falls back like an image, and the renderer draws the session's canvas in it.
        let is_canvas = input.starts_with("canvas") && !input[6..].starts_with(|c: char| c.is_alphanumeric() || c == '-');
        let is_chart = !is_canvas && input.starts_with("chart") && !input["chart".len()..].starts_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_');
        let table_tag = if is_canvas || is_chart { None } else { parse_table_tag(input) };
        let (input, tag_name) = if is_canvas {
            (&input[6..], NodeTag::Img)
        } else if is_chart {
            (&input["chart".len()..], NodeTag::Box)
        } else if let Some((_, _, rest)) = table_tag {
            (rest, NodeTag::Box)
        } else {
            context("Tag name", parse_tag_name)(input)?
        };
        let attrs_start = input;
        let (input, mut attrs) = context("Attributes", parse_attributes)(input)?;
        let mut chart_error = None;
        if is_chart {
            match chart_from_attributes(&attrs_start[..attrs_start.len() - input.len()], attrs.input_type.as_deref()) {
                Ok(spec) => attrs.chart = Some(Box::new(spec)),
                Err(e) => chart_error = Some(e),
            }
        }
        if let Some((role, _, _)) = table_tag {
            attrs.table_role = role;
        }
        if is_canvas {
            attrs.src = Some(oxiterm_proto::dom::CANVAS_SRC.to_string());
        } else if attrs.src.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(oxiterm_proto::dom::CANVAS_SRC)) {
            // an author cannot ask an <img> (or any other element) for the canvas of the session:
            // marked here (a child's parse error would only turn into text) and refused with a clear
            // message by `validate_media_nodes`
            attrs.src = Some(RESERVED_CANVAS_SRC.to_string());
        }

        if tag_name == NodeTag::For && attrs.each.is_none() {
            return Err(nom::Err::Failure(VerboseError {
                errors: vec![(input, VerboseErrorKind::Context("For node requires each attribute"))],
            }));
        }
        
        let (input, _) = multispace0(input)?;
        let (input, self_closing) = opt(nom_char('/'))(input)?;
        let (input, _) = multispace0(input)?;
        let (input, _) = context("Closing bracket", nom_char('>'))(input)?;
        
        if self_closing.is_some() {
            return Ok((input, ParsedNode {
                tag: tag_name,
                attrs,
                children: Vec::new(),
                text: None,
                unsupported: table_tag.and_then(|(r, n, _)| if r.is_none() { Some(n) } else { None }),
                error: chart_error,
            }));
        }

        let mut children = Vec::new();
        let mut text_content = String::new();
        let mut current_input = input;

        loop {
            let close_tag_name = if is_canvas { "canvas" } else if is_chart { "chart" } else if let Some((_, n, _)) = table_tag { n } else { tag_name_to_str(tag_name) };
            if let Ok((rem, text)) = take_until::<&str, &str, VerboseError<&str>>("<")(current_input) {
                if !text.is_empty() {
                    text_content.push_str(text);
                }
                current_input = rem;
            }

            let close_tag_res: ParseResult<&str> = recognize(tuple((tag("</"), tag(close_tag_name), multispace0, nom_char('>'))))(current_input);
            
            if let Ok((remaining, _)) = close_tag_res {
                current_input = remaining;
                break;
            }

            if let Ok((remaining, child)) = Self::parse_element(current_input) {
                children.push(child);
                current_input = remaining;
            } else {
                if let Some(c) = current_input.chars().next() {
                    text_content.push(c);
                    current_input = &current_input[c.len_utf8()..];
                } else {
                    break;
                }
            }
        }

        let text = if text_content.trim().is_empty() {
            None
        } else {
            Some(text_content.trim().to_string())
        };

        let error = chart_error.or_else(|| (is_chart && (!children.is_empty() || text.is_some())).then(|| "<chart> has no content (the data is in its attributes: values, series)".to_string()));
        Ok((current_input, ParsedNode {
            tag: tag_name,
            attrs,
            children,
            text,
            unsupported: table_tag.and_then(|(r, n, _)| if r.is_none() { Some(n) } else { None }),
            error,
        }))
    }
}

struct ParsedNode {
    tag: NodeTag,
    attrs: NodeAttributes,
    children: Vec<ParsedNode>,
    text: Option<String>,
    /// A table tag this parser knows but does not support (`<thead>`, `<caption>`, ...): refused by the lowering.
    unsupported: Option<&'static str>,
    /// An error found while reading the element (a bad `<chart>` attribute): the page is refused with it.
    /// It is kept here because a failing child element would otherwise be read as text by its parent.
    error: Option<String>,
}

/// Reads the raw attributes of a `<chart>` (the text `parse_attributes` consumed) into its model.
fn chart_from_attributes(consumed: &str, kind: Option<&str>) -> std::result::Result<oxiterm_proto::dom::ChartSpec, String> {
    let mut kv = Vec::new();
    let mut rest = consumed;
    while let Ok((r, (k, v))) = parse_attr_kv(rest) {
        kv.push((k, v));
        rest = r;
    }
    crate::chart::spec_from_attrs(&kv, kind)
}

/// Table tags and the role they lower to. Matched on a whole word: `<thead>` is not `<th>`.
const TABLE_TAGS: [(&str, Option<TableRole>); 10] = [
    ("table", Some(TableRole::Table)),
    ("tr", Some(TableRole::Row)),
    ("th", Some(TableRole::HeaderCell)),
    ("td", Some(TableRole::Cell)),
    ("thead", None),
    ("tbody", None),
    ("tfoot", None),
    ("caption", None),
    ("colgroup", None),
    ("col", None),
];

/// Reads a table tag name at `input` (after `<`): the role (None = an unsupported table tag), the
/// name, and the rest of the input. The match is exact (lower case), like every other tag: the close
/// tag is matched literally, so a case-insensitive open would swallow the rest of the page.
fn parse_table_tag(input: &str) -> Option<(Option<TableRole>, &'static str, &str)> {
    let end = input.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).unwrap_or(input.len());
    let word = &input[..end];
    TABLE_TAGS.iter().find(|(n, _)| *n == word).map(|(n, r)| (*r, *n, &input[end..]))
}

/// Lowers `<table>`/`<tr>`/`<th>`/`<td>` to boxes and text (U.Table, spec section 2): checks the
/// structure and the limits, wraps cell text in a `Text` child, splits the head rows from the body.
fn lower_tables(nodes: &mut [ParsedNode], inside_table: bool) -> Result<()> {
    for n in nodes.iter_mut() {
        if let Some(e) = &n.error {
            return Err(anyhow!("THTML Validation Error: {e}"));
        }
        if let Some(name) = n.unsupported {
            return Err(anyhow!("THTML Validation Error: <{name}> is not supported; a table is <table> of <tr> of <th>/<td> (leading <th> rows are the head)"));
        }
        match n.attrs.table_role {
            Some(TableRole::Table) => {
                if inside_table {
                    return Err(anyhow!("THTML Validation Error: a <table> cannot be nested in a table (no column model for it)"));
                }
                lower_table(n)?;
            }
            Some(role) => {
                return Err(anyhow!("THTML Validation Error: <{}> must be inside <table> (<tr> in <table>, <th>/<td> in <tr>)", role.tag_name()));
            }
            None => lower_tables(&mut n.children, inside_table)?,
        }
    }
    Ok(())
}

fn lower_table(t: &mut ParsedNode) -> Result<()> {
    use crate::table::{sanitize_cell, validate_row_action, DEFAULT_MAX_COL, MAX_CELLS, MAX_COLS};
    if let Some(a) = t.attrs.row_action.as_deref() {
        validate_row_action(a).map_err(|e| anyhow!("THTML Validation Error: <table> {e}"))?;
    }
    let max_col = t.attrs.max_col.unwrap_or(DEFAULT_MAX_COL);
    // Text between the rows is a mistake (an unknown or upper-case tag is read as text by this parser): refuse it, never drop it.
    if t.text.is_some() {
        return Err(anyhow!("THTML Validation Error: <table> may only contain <tr> (found text or an unknown tag between rows; tags are lower case)"));
    }
    let mut rows = std::mem::take(&mut t.children);
    let mut cells_total = 0usize;
    for r in &mut rows {
        if let Some(name) = r.unsupported {
            return Err(anyhow!("THTML Validation Error: <{name}> is not supported; a table is <table> of <tr> of <th>/<td> (leading <th> rows are the head)"));
        }
        if r.attrs.table_role != Some(TableRole::Row) {
            return Err(anyhow!("THTML Validation Error: <table> may only contain <tr>"));
        }
        if r.text.is_some() {
            return Err(anyhow!("THTML Validation Error: <tr> may only contain <th> and <td> (found text or an unknown tag; tags are lower case)"));
        }
        if r.children.len() > MAX_COLS {
            return Err(anyhow!("THTML Validation Error: a <tr> has {} cells; the limit is {MAX_COLS}", r.children.len()));
        }
        cells_total += r.children.len();
        if cells_total > MAX_CELLS {
            return Err(anyhow!("THTML Validation Error: the table has more than {MAX_CELLS} cells"));
        }
        for c in &mut r.children {
            if let Some(name) = c.unsupported {
                return Err(anyhow!("THTML Validation Error: <{name}> is not supported; a table is <table> of <tr> of <th>/<td> (leading <th> rows are the head)"));
            }
            if !c.attrs.table_role.is_some_and(TableRole::is_cell) {
                return Err(anyhow!("THTML Validation Error: <tr> may only contain <th> and <td>"));
            }
            lower_tables(&mut c.children, true)?;
            if c.children.iter().any(|k| !matches!(k.tag, NodeTag::Text | NodeTag::Button)) {
                return Err(anyhow!("THTML Validation Error: a table cell may only hold text, <text> or <button> (other elements have no place in the column model)"));
            }
            if let Some(text) = c.text.take() {
                let (short, cut) = sanitize_cell(&text, max_col);
                if cut {
                    c.attrs.alt = Some(sanitize_cell(&text, crate::table::MAX_MAX_COL).0);
                }
                let text = short;
                c.children.insert(0, ParsedNode { tag: NodeTag::Text, attrs: NodeAttributes::default(), children: Vec::new(), text: Some(text), unsupported: None, error: None });
            }
        }
    }
    let head = rows.iter().take_while(|r| !r.children.is_empty() && r.children.iter().all(|c| c.attrs.table_role == Some(TableRole::HeaderCell))).count();
    let body_rows = rows.split_off(head);
    let body = ParsedNode { tag: NodeTag::Box, attrs: crate::table::role_attrs(TableRole::Body), children: body_rows, text: None, unsupported: None, error: None };
    rows.push(body);
    t.children = rows;
    Ok(())
}

fn tag_name_to_str(tag: NodeTag) -> &'static str {
    match tag {
        NodeTag::Screen => "screen",
        NodeTag::Box => "box",
        NodeTag::Text => "text",
        NodeTag::Input => "input",
        NodeTag::Button => "button",
        NodeTag::Img => "img",
        NodeTag::Video => "video",
        NodeTag::For => "for",
        NodeTag::Diagram => "diagram",
    }
}

fn parse_tag_name(input: &str) -> ParseResult<'_, NodeTag> {
    alt((
        map(tag("screen"), |_| NodeTag::Screen),
        map(tag("box"), |_| NodeTag::Box),
        map(tag("text"), |_| NodeTag::Text),
        map(tag("input"), |_| NodeTag::Input),
        map(tag("button"), |_| NodeTag::Button),
        map(tag("img"), |_| NodeTag::Img),
        map(tag("video"), |_| NodeTag::Video),
        map(tag("for"), |_| NodeTag::For),
        map(tag("diagram"), |_| NodeTag::Diagram),
    ))(input)
}

fn parse_attributes(mut input: &str) -> ParseResult<'_, NodeAttributes> {
    let mut attrs = NodeAttributes::default();
    
    while let Ok((rem, (key, value))) = parse_attr_kv(input) {
        match key.as_str() {
            "id" => attrs.id = Some(value),
            "class" => attrs.class = value.split_whitespace().map(|s| s.to_string()).collect(),
            "style" => attrs.style_raw = Some(value),
            "src" => attrs.src = Some(value),
            "event-htmx" => attrs.event_htmx = Some(value),
            "bind-state" => attrs.bind_state = Some(value),
            "alt" => attrs.alt = Some(value),
            "placeholder" => attrs.placeholder = Some(value),
            "name" => attrs.name = Some(value),
            "bind-show" => attrs.bind_show = Some(value),
            "bind-value" => attrs.bind_value = Some(value),
            "each" => attrs.each = Some(value),
            "type" => attrs.input_type = Some(value),
            "preview" => attrs.preview = Some(value),
            "preview-anchor" => attrs.preview_anchor = Some(value),
            "draggable" => attrs.draggable = Some(value == "true" || value.is_empty()),
            "drag-handle" => attrs.drag_handle = Some(value == "true" || value.is_empty()),
            "drag-bounds" => attrs.drag_bounds = Some(value),
            "drag-state-x" => attrs.drag_state_x = Some(value),
            "drag-state-y" => attrs.drag_state_y = Some(value),
            "event-drag-end" => attrs.event_drag_end = Some(value),
            "bind-width" => attrs.bind_width = Some(value),
            "bind-height" => attrs.bind_height = Some(value),
            "bind-top" => attrs.bind_top = Some(value),
            "bind-left" => attrs.bind_left = Some(value),
            "bind-opacity" => attrs.bind_opacity = Some(value),
            "bind-z-index" => attrs.bind_z_index = Some(value),
            "align" => attrs.align = oxiterm_proto::dom::CellAlign::parse(&value),
            "rows" => attrs.rows = Some(sanitize_htmx_value(&value)),
            "row-action" => attrs.row_action = Some(sanitize_htmx_value(&value)),
            "max-col" => attrs.max_col = value.trim().parse::<u16>().ok().map(|v| v.clamp(crate::table::MIN_MAX_COL, crate::table::MAX_MAX_COL)),
            "width" => attrs.px_width = value.trim().parse().ok(),
            "height" => attrs.px_height = value.trim().parse().ok(),
            "artboard" => attrs.artboard = Some(value),
            "state-machine" => attrs.state_machine = Some(value),
            "animation" => attrs.animation = Some(value),
            "fit" => attrs.fit = Some(value),
            "rive-inputs" => attrs.rive_inputs = Some(value),
            _ => {}
        }
        input = rem;
    }
    
    Ok((input, attrs))
}

fn parse_attr_kv(input: &str) -> ParseResult<'_, (String, String)> {
    let (input, _) = multispace1(input)?;
    let (input, key) = take_while1(|c: char| c.is_alphanumeric() || c == '-' || c == '_')(input)?;
    let (input, _) = multispace0(input)?;
    let (input, _) = nom_char('=')(input)?;
    let (input, _) = multispace0(input)?;
    let (input, value) = delimited(nom_char('"'), take_until("\""), nom_char('"'))(input)?;
    
    let value = match key {
        "style" => sanitize_style_raw(value),
        "event-htmx" => sanitize_htmx_value(value),
        "bind-state" => sanitize_htmx_value(value),
        "event-drag-end" => sanitize_htmx_value(value),
        _ => value.to_string(),
    };
    
    Ok((input, (key.to_string(), value)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_simple() {
        let input = r#"<box id="main"><text>Hello</text></box>"#;
        let doc = THTMLParser::parse(input).unwrap();
        let root = doc.get_root();
        assert_eq!(root.tag, NodeTag::Screen);
        assert_eq!(root.children.len(), 1);
        
        let box_id = root.children[0];
        let box_node = doc.get_node(box_id).unwrap();
        assert_eq!(box_node.tag, NodeTag::Box);
        assert_eq!(box_node.attrs.id, Some("main".to_string()));
        assert_eq!(box_node.children.len(), 1);
        
        let text_id = box_node.children[0];
        let text_node = doc.get_node(text_id).unwrap();
        assert_eq!(text_node.text, Some("Hello".to_string()));
    }

    #[test]
    fn test_parse_image() {
        let input = r#"<img src="logo.png" style="width: 32; height: 16;" />"#;
        let doc = THTMLParser::parse(input).unwrap();
        let root = doc.get_root();
        assert_eq!(root.children.len(), 1);
        let img_id = root.children[0];
        let img_node = doc.get_node(img_id).unwrap();
        assert_eq!(img_node.tag, NodeTag::Img);
        assert_eq!(img_node.attrs.src, Some("logo.png".to_string()));
        assert_eq!(img_node.style.width, Some(32.0));
        assert_eq!(img_node.style.height, Some(16.0));
    }

    #[test]
    fn test_parse_video() {
        let input = r#"<video src="clip.mp4" style="width: 40; height: 20;" />"#;
        let doc = THTMLParser::parse(input).unwrap();
        let root = doc.get_root();
        assert_eq!(root.children.len(), 1);
        let vid_id = root.children[0];
        let vid_node = doc.get_node(vid_id).unwrap();
        assert_eq!(vid_node.tag, NodeTag::Video);
        assert_eq!(vid_node.attrs.src, Some("clip.mp4".to_string()));
        assert_eq!(vid_node.style.width, Some(40.0));
        assert_eq!(vid_node.style.height, Some(20.0));
    }

    #[test]
    fn test_sanitize_style() {
        let input = "\x1b[31mred text\x1b[0m";
        let sanitized = sanitize_style_raw(input);
        assert_eq!(sanitized, "red text");
    }

    #[test]
    fn test_sanitize_htmx() {
        let input = "alert('xss');/path/to/target";
        let sanitized = sanitize_htmx_value(input);
        assert!(!sanitized.contains('('));
        assert!(!sanitized.contains('\''));
        assert!(sanitized.contains("/path/to/target"));
    }

    #[test]
    fn test_parse_nested() {
        let input = r#"<box><box><text>Deep</text></box></box>"#;
        let doc = THTMLParser::parse(input).unwrap();
        let root = doc.get_root();
        assert_eq!(root.children.len(), 1);
    }

    #[test]
    fn test_parse_attributes_extra() {
        let input = r#"<button id="btn" bind-state="count" event-htmx="inc:count">Go</button>"#;
        let doc = THTMLParser::parse(input).unwrap();
        let root = doc.get_root();
        let btn_id = root.children[0];
        let btn = doc.get_node(btn_id).unwrap();
        assert_eq!(btn.attrs.id, Some("btn".to_string()));
        assert_eq!(btn.attrs.bind_state, Some("count".to_string()));
        assert_eq!(btn.attrs.event_htmx, Some("inc:count".to_string()));
    }

    #[test]
    fn test_t19_diagram_without_alt_fails_validation() {
        let input = r#"<screen><diagram src="examples/assets/flow.mmd" style="width: 20; height: 10;" /></screen>"#;
        let res = THTMLParser::parse(input);
        assert!(res.is_err());
        let msg = res.err().unwrap().to_string();
        assert!(msg.contains("alt"), "Error message must name missing alt attribute, got: {}", msg);
    }

    #[test]
    fn test_t20_diagram_invalid_preview_value_fails() {
        let input = r#"<screen><diagram src="examples/assets/flow.mmd" alt="Test" preview="cropp" style="width: 20; height: 10;" /></screen>"#;
        let res = THTMLParser::parse(input);
        assert!(res.is_err());
        let msg = res.err().unwrap().to_string();
        assert!(msg.contains("cropp") || msg.contains("preview"), "Error message must name invalid preview value, got: {}", msg);
    }

    #[test]
    fn test_t21_diagram_preview_anchor_without_crop_fails() {
        let input = r#"<screen><diagram src="examples/assets/flow.mmd" alt="Test" preview="minimap" preview-anchor="nodeA" style="width: 20; height: 10;" /></screen>"#;
        let res = THTMLParser::parse(input);
        assert!(res.is_err());
        let msg = res.err().unwrap().to_string();
        assert!(msg.contains("preview-anchor"), "Error message must name preview-anchor error, got: {}", msg);
    }

    #[test]
    fn test_bind_show_parsing() {
        let input = r#"<box id="box1" bind-show="tab=home"></box>"#;
        let doc = THTMLParser::parse(input).unwrap();
        let root = doc.get_root();
        let box1 = doc.get_node(root.children[0]).unwrap();
        assert_eq!(box1.attrs.bind_show, Some("tab=home".to_string()));

        let input2 = r#"<box id="box2" bind-show="logged_in"></box>"#;
        let doc2 = THTMLParser::parse(input2).unwrap();
        let root2 = doc2.get_root();
        let box2 = doc2.get_node(root2.children[0]).unwrap();
        assert_eq!(box2.attrs.bind_show, Some("logged_in".to_string()));

        let input3 = r#"<box id="box3"></box>"#;
        let doc3 = THTMLParser::parse(input3).unwrap();
        let root3 = doc3.get_root();
        let box3 = doc3.get_node(root3.children[0]).unwrap();
        assert_eq!(box3.attrs.bind_show, None);
    }

    #[test]
    fn test_bind_style_attributes_parsing() {
        let input = r#"<box id="dyn" bind-width="w" bind-height="h" bind-top="t" bind-left="l" bind-opacity="op" bind-z-index="z"></box>"#;
        let doc = THTMLParser::parse(input).unwrap();
        let root = doc.get_root();
        let node = doc.get_node(root.children[0]).unwrap();
        assert_eq!(node.attrs.bind_width, Some("w".to_string()));
        assert_eq!(node.attrs.bind_height, Some("h".to_string()));
        assert_eq!(node.attrs.bind_top, Some("t".to_string()));
        assert_eq!(node.attrs.bind_left, Some("l".to_string()));
        assert_eq!(node.attrs.bind_opacity, Some("op".to_string()));
        assert_eq!(node.attrs.bind_z_index, Some("z".to_string()));
    }

    #[test]
    fn test_parse_inline_style() {
        let input = r#"<box style="fg: red; bg: #0000ff; width: 50; flex-direction: column;">Styled</box>"#;
        let doc = THTMLParser::parse(input).unwrap();
        let root = doc.get_root();
        let box_node = doc.get_node(root.children[0]).unwrap();
        
        assert_eq!(box_node.style.width, Some(50.0));
        assert_eq!(box_node.style.flex_direction, oxiterm_proto::style::FlexDirection::Column);
        assert_eq!(box_node.style.fg, oxiterm_proto::style::AnsiColor::TrueColor(255, 0, 0));
        assert_eq!(box_node.style.bg, oxiterm_proto::style::AnsiColor::TrueColor(0, 0, 255));
    }

    #[test]
    fn test_parse_style_missing_semicolon() {
        let input = r#"<box style="fg: red">Styled</box>"#;
        let doc = THTMLParser::parse(input).unwrap();
        let root = doc.get_root();
        let box_node = doc.get_node(root.children[0]).unwrap();
        assert_eq!(box_node.style.fg, oxiterm_proto::style::AnsiColor::TrueColor(255, 0, 0));

        let css = ".myclass { fg: green }";
        let stylesheet = crate::parser::tcss::parse_tcss(css).unwrap();
        assert_eq!(stylesheet.rules.len(), 1);
        let (_selector, decls) = &stylesheet.rules[0];
        assert_eq!(decls.len(), 1);
    }

    fn fg_of(doc: &THTMLDocument, class_idx: usize) -> oxiterm_proto::style::AnsiColor {
        let root = doc.get_root();
        doc.get_node(root.children[class_idx]).unwrap().style.fg.clone()
    }

    const MEDIA_DOC: &str = r#"<style>
        .a { fg: red; }
        @media (render: gui) { .a { fg: blue; } }
        @media (render: tui) { .a { fg: green; } }
    </style><box class="a">x</box>"#;

    #[test]
    fn test_media_render_gui_only_applies_in_gui() {
        use oxiterm_proto::style::{AnsiColor, RenderMode};
        let tui = THTMLParser::parse(MEDIA_DOC).unwrap();
        assert_eq!(fg_of(&tui, 0), AnsiColor::TrueColor(0, 255, 0));
        let gui = THTMLParser::parse_with_mode(MEDIA_DOC, RenderMode::Gui).unwrap();
        assert_eq!(fg_of(&gui, 0), AnsiColor::TrueColor(0, 0, 255));
        let tui2 = THTMLParser::parse_with_mode(MEDIA_DOC, RenderMode::Tui).unwrap();
        assert_eq!(fg_of(&tui2, 0), fg_of(&tui, 0));
    }

    #[test]
    fn test_media_gui_ignored_by_parse() {
        use oxiterm_proto::style::{AnsiColor, RenderMode};
        let src = r#"<style>@media (render: gui) { .a { fg: blue; } }</style><box class="a">x</box>"#;
        let tui = THTMLParser::parse(src).unwrap();
        assert_ne!(fg_of(&tui, 0), AnsiColor::TrueColor(0, 0, 255));
        let gui = THTMLParser::parse_with_mode(src, RenderMode::Gui).unwrap();
        assert_eq!(fg_of(&gui, 0), AnsiColor::TrueColor(0, 0, 255));
    }

    #[test]
    fn test_media_whitespace_and_case_insensitive() {
        use oxiterm_proto::style::{AnsiColor, RenderMode};
        let src = "<style>@MEDIA(  RENDER :GUI  ){.a{fg:blue}}</style><box class=\"a\">x</box>";
        let gui = THTMLParser::parse_with_mode(src, RenderMode::Gui).unwrap();
        assert_eq!(fg_of(&gui, 0), AnsiColor::TrueColor(0, 0, 255));
    }

    #[test]
    fn test_media_unknown_query_skipped_rest_applies() {
        use oxiterm_proto::style::{AnsiColor, RenderMode};
        let src = r#"<style>
            .a { fg: red; }
            @media screen { .a { fg: blue; } }
            @media (render: tui) and (min-width: 3) { .a { fg: blue; } }
            @media (render: hologram) { .a { fg: blue; } }
            @media (color) { .a { fg: blue; } .b { fg: blue; } }
            .a { bg: yellow; }
        </style><box class="a">x</box>"#;
        for mode in [RenderMode::Tui, RenderMode::Gui] {
            let doc = THTMLParser::parse_with_mode(src, mode).unwrap();
            let n = doc.get_node(doc.get_root().children[0]).unwrap();
            assert_eq!(n.style.fg, AnsiColor::TrueColor(255, 0, 0), "{mode:?}");
            assert_eq!(n.style.bg, AnsiColor::TrueColor(255, 255, 0), "{mode:?}");
        }
    }

    #[test]
    fn test_unbalanced_paren_does_not_swallow_following_rules() {
        use oxiterm_proto::style::AnsiColor;
        let src = r#"<style>.a { fg: rgb(1,2,3; } .b { fg: red; }</style><box class="b">x</box>"#;
        let doc = THTMLParser::parse(src).unwrap();
        assert_eq!(fg_of(&doc, 0), AnsiColor::TrueColor(255, 0, 0));
    }

    #[test]
    fn test_media_cascade_order_preserved() {
        use oxiterm_proto::style::{AnsiColor, RenderMode};
        // Unconditional before and after the media block: later source wins.
        let after = r#"<style>.a { fg: red; } @media (render: gui) { .a { fg: blue; } } .a { fg: yellow; }</style><box class="a">x</box>"#;
        let gui = THTMLParser::parse_with_mode(after, RenderMode::Gui).unwrap();
        assert_eq!(fg_of(&gui, 0), AnsiColor::TrueColor(255, 255, 0));
        // Media block last: it overrides the earlier unconditional rule only in its mode.
        let last = r#"<style>.a { fg: red; } .a { bg: black; } @media (render: gui) { .a { fg: blue; } }</style><box class="a">x</box>"#;
        let gui = THTMLParser::parse_with_mode(last, RenderMode::Gui).unwrap();
        assert_eq!(fg_of(&gui, 0), AnsiColor::TrueColor(0, 0, 255));
        let tui = THTMLParser::parse(last).unwrap();
        assert_eq!(fg_of(&tui, 0), AnsiColor::TrueColor(255, 0, 0));
    }

    #[test]
    fn test_gui_only_properties_do_not_break_rule() {
        use oxiterm_proto::style::AnsiColor;
        let src = r#"<style>.a {
            fg: red;
            border-radius: 6px;
            box-shadow: 0 4px 12px rgba(0,0,0,.3), inset 0 1px 0 rgba(255,255,255,.1);
            font-family: "Inter", 'Helvetica; Neue', sans-serif;
            font-size: 14px
        }
        .a { bg: blue; }</style><box class="a">x</box>"#;
        let doc = THTMLParser::parse(src).unwrap();
        let n = doc.get_node(doc.get_root().children[0]).unwrap();
        assert_eq!(n.style.fg, AnsiColor::TrueColor(255, 0, 0));
        assert_eq!(n.style.bg, AnsiColor::TrueColor(0, 0, 255));
        // Last declaration without a semicolon, directly before `}`, also survives.
        let src2 = r#"<style>.a { font-family: "Inter"; fg: red }</style><box class="a">x</box>"#;
        let doc = THTMLParser::parse(src2).unwrap();
        assert_eq!(fg_of(&doc, 0), AnsiColor::TrueColor(255, 0, 0));
    }

    #[test]
    fn test_extract_style_block() {
        let input = "
            <style>
                .btn { fg: red; }
            </style>
            <box class=\"btn\">Hello</box>
            <style type=\"text/css\">
                #main { bg: blue; }
            </style>
        ";
        let (cleaned, styles) = extract_style_block(input);
        assert!(!cleaned.contains("<style>"));
        assert!(!cleaned.contains("</style>"));
        assert!(cleaned.contains("<box class=\"btn\">Hello</box>"));
        assert!(styles.contains(".btn { fg: red; }"));
        assert!(styles.contains("#main { bg: blue; }"));
    }

    #[test]
    fn test_entity_decoding() {
        let input = r#"<text>Arc&lt;Vec&lt;u8&gt;&gt; &amp; &quot;test&quot;</text>"#;
        let doc = THTMLParser::parse(input).unwrap();
        let root = doc.get_root();
        let node = doc.get_node(root.children[0]).unwrap();
        assert_eq!(node.text.as_deref(), Some("Arc<Vec<u8>> & \"test\""));
    }

    #[test]
    fn test_23_for_validation_requires_each() {
        let valid_input = r#"<for each="items"><text>item</text></for>"#;
        let doc = THTMLParser::parse(valid_input);
        assert!(doc.is_ok());

        let invalid_input = r#"<for><text>item</text></for>"#;
        let doc = THTMLParser::parse(invalid_input);
        assert!(doc.is_err());
    }

    #[test]
    fn test_30_parse_password_input() {
        let input = r#"<input type="password" />"#;
        let doc = THTMLParser::parse(input).unwrap();
        let root = doc.get_root();
        let node = doc.get_node(root.children[0]).unwrap();
        assert_eq!(node.attrs.input_type.as_deref(), Some("password"));
    }

    #[test]
    fn test_contract_1_valid_img_dimensions() {
        let input = r#"<img src="x.svg" style="width:10; height:5;" />"#;
        assert!(THTMLParser::parse(input).is_ok());
    }

    #[test]
    fn test_contract_2_missing_height_error() {
        let input = r#"<img src="x.svg" style="width:10;" />"#;
        let err_msg = match THTMLParser::parse(input) {
            Err(e) => e.to_string(),
            Ok(_) => panic!("expected parse error"),
        };
        assert!(err_msg.contains("Missing:  height"));
        assert!(err_msg.contains("src=\"x.svg\""));
    }

    #[test]
    fn test_contract_3_missing_src_error() {
        let input = r#"<img style="width:10; height:5;" />"#;
        let err_msg = match THTMLParser::parse(input) {
            Err(e) => e.to_string(),
            Ok(_) => panic!("expected parse error"),
        };
        assert!(err_msg.contains("Missing:  src"));
    }

    #[test]
    fn test_contract_4_missing_both_dimensions_error() {
        let input = r#"<img src="x.svg" />"#;
        let err_msg = match THTMLParser::parse(input) {
            Err(e) => e.to_string(),
            Ok(_) => panic!("expected parse error"),
        };
        assert!(err_msg.contains("width"));
        assert!(err_msg.contains("height"));
    }

    #[test]
    fn test_contract_5_dimensions_via_tcss_class() {
        let input = r#"
            <style>
                .thumb { width: 10; height: 5; }
            </style>
            <img class="thumb" src="x.svg" />
        "#;
        assert!(THTMLParser::parse(input).is_ok());
    }

    #[test]
    fn test_contract_6_valid_video_dimensions() {
        let input = r#"<video src="v.mp4" style="width:20; height:8;" />"#;
        assert!(THTMLParser::parse(input).is_ok());
    }

    #[test]
    fn test_contract_7_video_missing_dimensions_error() {
        let input = r#"<video src="v.mp4" />"#;
        let err_msg = match THTMLParser::parse(input) {
            Err(e) => e.to_string(),
            Ok(_) => panic!("expected parse error"),
        };
        assert!(err_msg.contains("<video> requires explicit dimensions"));
    }

    #[test]
    fn test_contract_8_error_message_contains_literal_src() {
        let input = r#"<img src="custom/path/mascot.svg" style="width: 10;" />"#;
        let err_msg = match THTMLParser::parse(input) {
            Err(e) => e.to_string(),
            Ok(_) => panic!("expected parse error"),
        };
        assert!(err_msg.contains("src=\"custom/path/mascot.svg\""));
    }

    #[test]
    fn test_parse_inline_and_src_oxs_scripts() {
        let input = r#"
<screen>
  <script lang="oxs">
    export function main(): void { if (1 < 2 && 3 > 1) {} }
  </script>
  <script lang="oxs" src="counter.oxs" caps="ui" state-keys="step, mode" />
  <text>Hello</text>
</screen>
"#;
        let doc = THTMLParser::parse(input).unwrap();
        assert_eq!(doc.scripts().len(), 2);
        assert_eq!(doc.scripts()[0].src, None);
        assert_eq!(doc.scripts()[0].state_keys, None);
        assert!(doc.scripts()[0].inline.as_deref().unwrap().contains("1 < 2 && 3 > 1"));
        assert_eq!(doc.scripts()[1].src.as_deref(), Some("counter.oxs"));
        assert_eq!(doc.scripts()[1].caps.as_deref(), Some(&["ui".to_string()][..]));
        assert_eq!(
            doc.scripts()[1].state_keys.as_deref(),
            Some(&["step".to_string(), "mode".to_string()][..])
        );
        assert_eq!(doc.scripts()[1].inline, None);

        let keys_alias = THTMLParser::parse(r#"<screen><script lang="oxs" src="a.oxs" keys="k1, k2" /><text>ok</text></screen>"#).unwrap();
        assert_eq!(
            keys_alias.scripts()[0].state_keys.as_deref(),
            Some(&["k1".to_string(), "k2".to_string()][..])
        );
    }

    #[test]
    fn test_parse_invalid_script_rejected() {
        assert!(THTMLParser::parse(r#"<screen><script>foo()</script></screen>"#).is_err());
        assert!(THTMLParser::parse(r#"<screen><script lang="js">1</script></screen>"#).is_err());
        assert!(THTMLParser::parse(r#"<screen><script lang="oxs" src="a.oxs">code()</script></screen>"#).is_err());
        assert!(THTMLParser::parse(r#"<screen><script lang="oxs"></script></screen>"#).is_err());
        assert!(THTMLParser::parse(r#"<screen><script lang="oxs">const s = "unterminated </script>"#).is_err());
    }

    #[test]
    fn test_inline_script_close_tag_inside_literals_and_comments() {
        let input = r#"<screen>
  <script lang="oxs">
    // </script> in line comment
    /* </script> in block comment */
    const A: string = "</script>";
    const B: string = `</script> ${"nested </script>"} </script>`;
    export function main(): void {}
  </script>
  <text>visible</text>
</screen>"#;
        let doc = THTMLParser::parse(input).unwrap();
        assert_eq!(doc.scripts().len(), 1);
        let inline = doc.scripts()[0].inline.as_deref().unwrap();
        assert!(inline.contains("const A: string = \"</script>\";"));
        assert!(inline.contains("const B: string"));
        let texts: Vec<&str> = doc.arena.iter().filter_map(|(_, n)| n.text.as_deref()).collect();
        assert_eq!(texts, vec!["visible"]);
    }
}
