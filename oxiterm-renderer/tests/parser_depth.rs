//! Nesting-depth limit of the THTML parser (BAD ACTOR BA-UT-07): a page with thousands of nested
//! elements must be refused with a parse error, not overflow the stack of the whole process.
#![allow(clippy::pedantic)]

use oxiterm_proto::style::RenderMode;
use oxiterm_renderer::layout::engine::LayoutEngine;
use oxiterm_renderer::parser::thtml::MAX_NESTING_DEPTH;
use oxiterm_renderer::parser::THTMLParser;
use oxiterm_renderer::render::renderer::Renderer;
use oxiterm_renderer::CellBuffer;
use oxiterm_proto::style::TerminalProfile;

fn nested(depth: usize) -> String {
    format!("{}<text>x</text>{}", "<box>".repeat(depth - 1), "</box>".repeat(depth - 1))
}

/// Runs `f` on a thread with the smallest stack the server gives a session (2 MiB is the Rust test
/// default; the point is that the refusal does not depend on a large stack).
fn small_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new().stack_size(2 * 1024 * 1024).spawn(f).unwrap().join().unwrap()
}

#[test]
fn thousands_of_nested_boxes_are_a_parse_error_not_a_crash() {
    let err = small_stack(|| THTMLParser::parse(&nested(5000)).err().map(|e| e.to_string()));
    let msg = err.expect("5000 nested elements must be refused");
    assert!(msg.contains("nested more than"), "unexpected message: {msg}");
}

#[test]
fn the_limit_is_exact_and_the_parser_recovers() {
    small_stack(|| {
        let max = MAX_NESTING_DEPTH as usize;
        assert!(THTMLParser::parse(&nested(max)).is_ok(), "{max} levels must parse");
        assert!(THTMLParser::parse(&nested(max + 1)).is_err(), "{} levels must be refused", max + 1);
        // the depth counter is balanced after a refusal
        assert!(THTMLParser::parse(&nested(max)).is_ok());
        assert!(THTMLParser::parse("<box><text>ok</text></box>").is_ok());
    });
}

#[test]
fn a_page_at_the_limit_still_lays_out_and_renders_on_a_small_stack() {
    small_stack(|| {
        let max = MAX_NESTING_DEPTH as usize;
        let mut doc = THTMLParser::parse(&nested(max)).unwrap();
        let mut engine = LayoutEngine::with_mode(RenderMode::Tui);
        let layout = engine.compute(&mut doc, 40, 0, None).unwrap();
        let mut buf = CellBuffer::new(40, 10);
        let profile = TerminalProfile::default();
        Renderer::render_frame_mode(&doc, &layout, &mut buf, &profile, None, None, 0, RenderMode::Tui);
    });
}
