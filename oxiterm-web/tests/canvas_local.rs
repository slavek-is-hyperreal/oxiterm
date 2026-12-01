//! 8.Draw in the local mode glue (`LocalSession`, no browser): the canvas page draws in the
//! browser's own core; the display list carries half-block cells and changes with the frames.
#![cfg(feature = "local")]

use oxiterm_core::script::PageScriptEnv;
use oxiterm_renderer::render::display_list::DisplayItem;
use oxiterm_web::local::{LocalConfig, LocalSession};

const THTML: &str = include_str!("../../examples/canvas-ball.thtml");
const OXS: &str = include_str!("../../examples/canvas-ball.oxs");

fn blocks(list: &oxiterm_renderer::render::display_list::DisplayList) -> Vec<(char, String)> {
    let mut v = Vec::new();
    for it in &list.items {
        if let DisplayItem::CellGrid { cells, .. } = it {
            for c in cells {
                if matches!(c.ch, '▀' | '▄' | '█') {
                    v.push((c.ch, format!("{:?}{:?}", c.fg, c.bg)));
                }
            }
        }
    }
    v
}

#[test]
fn canvas_page_draws_half_blocks_and_animates() {
    let cfg = LocalConfig { start_page: "canvas-ball.thtml".into(), cols: 80, rows: 30, mobile: false, actions: false, app_token: String::new() };
    let mut s = LocalSession::new_with_env(&cfg, vec![("canvas-ball.thtml".into(), THTML.into())], Vec::new(), vec![("canvas-ball.oxs".into(), OXS.into())], PageScriptEnv::default(), 0.0).unwrap();
    s.pump(1.0);
    assert_eq!(s.script_error(), None);
    let first = s.last_list().expect("a frame was painted");
    let a = blocks(&first);
    assert!(a.len() > 100, "the canvas is drawn as half blocks, got {}", a.len());
    // 30 frames later the ball has moved: the cells differ
    let mut t = 1.0;
    for _ in 0..30 {
        t += 34.0;
        s.pump(t);
    }
    assert_eq!(s.script_error(), None);
    let b = blocks(&s.last_list().unwrap());
    assert_ne!(a, b, "the animation advanced");
}
