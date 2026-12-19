//! Stage U.Archaic, level A5: golden renders of the demo pages as a teletype prints them
//! (page text + numbered choices). Bless with `BLESS_TELETYPE=1 cargo test -p oxiterm-server --test golden_teletype`.
#![allow(clippy::pedantic)]

use std::path::Path;

use oxiterm_core::state::StateManager;
use oxiterm_core::teletype::{build_page, page_width};
use oxiterm_proto::dom::{NodeId, NodeTag};
use oxiterm_proto::style::{ArchaicLevel, TerminalProfile};
use oxiterm_renderer::layout::engine::LayoutEngine;
use oxiterm_renderer::parser::THTMLParser;

const PAGES: &[(&str, &str)] = &[
    ("index.thtml", "index"),
    ("features.thtml", "features"),
    ("demos/showcase.thtml", "demos__showcase"),
    ("demos/diagram.thtml", "demos__diagram"),
    ("demos/counter.thtml", "demos__counter"),
    ("demos/input.thtml", "demos__input"),
    ("demos/chart.thtml", "demos__chart"),
];

/// Same rule as `EventLoop::rebuild_focusable_nodes`, without the `bind-show` filter (no state).
fn focusables(doc: &oxiterm_renderer::document::THTMLDocument) -> Vec<NodeId> {
    let mut nodes = Vec::new();
    let mut stack = vec![doc.root];
    while let Some(id) = stack.pop() {
        if let Some(n) = doc.arena.get(id) {
            if n.attrs.event_htmx.is_some() || (n.tag == NodeTag::Input && n.attrs.bind_value.is_some()) {
                nodes.push(id);
            }
            for &c in n.children.iter().rev() {
                stack.push(c);
            }
        }
    }
    nodes
}

fn render(page_rel: &str, cols: u16) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let examples = root.join("../examples").canonicalize().unwrap();
    let path = examples.join(page_rel);
    let src = std::fs::read_to_string(&path).unwrap();
    let mut doc = THTMLParser::parse(&src).unwrap();
    let width = page_width(cols);
    let mut engine = LayoutEngine::new();
    engine.set_viewport_rows(1);
    engine.set_static_draggable(true);
    let layout = engine.compute(&mut doc, width, 0, None).unwrap();
    let mut profile = TerminalProfile::default();
    profile.apply_archaic_level(ArchaicLevel::A5);
    let state = StateManager::new();
    let foc = focusables(&doc);
    let page = build_page(&doc, &layout, &profile, path.parent(), Some(&examples), &foc, &state, width);
    page.render().replace("\r\n", "\n")
}

#[test]
fn a5_golden_renders_of_the_demo_pages() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden_teletype");
    let bless = std::env::var("BLESS_TELETYPE").is_ok();
    let mut failures = Vec::new();
    for &(page, stem) in PAGES {
        for cols in [80u16, 72] {
            let actual = render(page, cols);
            // The wire alphabet: printable ASCII and newlines only.
            assert!(actual.chars().all(|c| c == '\n' || (' '..='~').contains(&c)), "{page}@{cols}: non-ASCII output");
            assert!(actual.lines().all(|l| l.chars().count() <= usize::from(page_width(cols)) + 24), "{page}@{cols}: line too long");
            assert!(actual.contains("Choices:") || actual.contains("nothing to choose"), "{page}@{cols}: no menu");
            let file = dir.join(format!("{stem}@A5-{cols}.txt"));
            if bless {
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(&file, &actual).unwrap();
                continue;
            }
            match std::fs::read_to_string(&file) {
                Ok(exp) if exp == actual => {}
                Ok(_) => failures.push(format!("{}: differs", file.display())),
                Err(_) => failures.push(format!("{}: missing", file.display())),
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
