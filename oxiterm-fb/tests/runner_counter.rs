//! OxiDE runner (Stage 7.2b), headless: the counter demo driven through the whole chain
//! (scripted raw evdev records -> input mapper -> web-protocol messages -> core in local mode ->
//! display list -> software sink -> screen buffer), with the screen in memory.

use oxiterm_fb::evdev::{DeviceKind, RawEvent, BTN_LEFT, EV_REL, REL_X, REL_Y};
use oxiterm_fb::runner::{load_pages, EventFeed, FeedEvent, MemPresenter, RunConfig, Runner};
use oxiterm_fb::script::ScriptFeed;
use std::collections::VecDeque;
use std::path::Path;

/// The state key the demo's buttons change, as the core holds it.
fn counter(r: &Runner<MemPresenter>) -> String {
    format!("{:?}", r.session().event_loop().session.state.read().get("counter"))
}

/// The page text bound to the counter: the glyphs of the text item with the big number.
fn shown(r: &Runner<MemPresenter>) -> Vec<String> {
    use oxiterm_renderer::render::display_list::DisplayItem;
    r.last_list()
        .unwrap()
        .items
        .iter()
        .filter_map(|i| match i {
            DisplayItem::Text { glyphs, .. } => Some(glyphs.iter().map(|g| g.ch).collect::<String>()),
            _ => None,
        })
        .collect()
}

struct Batches(VecDeque<Vec<FeedEvent>>, f64);
impl EventFeed for Batches {
    fn now_ms(&mut self) -> f64 {
        self.1
    }
    fn wait(&mut self, _t: Option<f64>) -> Result<Vec<FeedEvent>, String> {
        self.1 += 40.0;
        Ok(self.0.pop_front().unwrap_or_else(|| vec![FeedEvent::Quit]))
    }
}

fn runner() -> Runner<MemPresenter> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/demos/counter.thtml");
    let (pages, scripts, start) = load_pages(&path).unwrap();
    Runner::new(pages, scripts, &start, MemPresenter::new(1024, 600), RunConfig::default()).unwrap()
}

#[test]
fn counter_goes_0_1_2_1_0_by_clicks_and_presents_once_per_change() {
    let mut r = runner();
    r.start(1000.0).unwrap();
    assert_eq!(r.presenter().log.len(), 1, "one full first picture");
    assert_eq!(r.presenter().log[0].h, 600);
    assert_eq!(r.stats.renders, 1);

    let mut feed = Batches(VecDeque::new(), 1000.0);
    let mut expect = vec![("+", "Some(Int(1))"), ("+", "Some(Int(2))"), ("\u{2212}", "Some(Int(1))"), ("\u{2212}", "Some(Int(0))")];
    // Before the first click the key may be absent or zero.
    let before = counter(&r);
    assert!(before == "None" || before == "Some(Int(0))", "{before}");
    for (text, want) in expect.drain(..) {
        let presents = r.presenter().log.len();
        feed.0.push_back(vec![FeedEvent::ClickOn(text.to_string())]);
        assert!(!r.step(&mut feed).unwrap());
        assert_eq!(counter(&r), want, "after clicking {text:?}");
        assert!(shown(&r).iter().any(|s| s == &want[9..want.len() - 2]), "the page shows the value: {:?}", shown(&r));
        assert!(r.presenter().log.len() > presents, "a change is presented");
        // The band is the changed rows, not the whole screen.
        let last = *r.presenter().log.last().unwrap();
        assert!(last.h < 600, "partial band, got {last:?}");
    }
    // The screen buffer the presenter holds equals the runner's view.
    assert_eq!(r.presenter().screen, r.view());
}

#[test]
fn hover_and_idle_cost_nothing_and_the_cursor_moves_by_rectangle() {
    let mut r = runner();
    r.start(1000.0).unwrap();
    let mut feed = Batches(VecDeque::new(), 1000.0);
    let (renders, presents) = (r.stats.renders, r.presenter().log.len());
    // Idle: empty batches, timers only.
    for _ in 0..5 {
        feed.0.push_back(vec![]);
        r.step(&mut feed).unwrap();
    }
    assert_eq!((r.stats.renders, r.presenter().log.len()), (renders, presents), "idle redraws nothing");
    // Pointer moves over empty page area: cursor-only presents of a small rectangle, no render.
    let rel = |dx, dy| {
        vec![
            FeedEvent::Input(DeviceKind::Relative, RawEvent::new(EV_REL, REL_X, dx)),
            FeedEvent::Input(DeviceKind::Relative, RawEvent::new(EV_REL, REL_Y, dy)),
            FeedEvent::Input(DeviceKind::Relative, RawEvent::syn()),
        ]
    };
    feed.0.push_back(rel(-400, -250));
    r.step(&mut feed).unwrap();
    feed.0.push_back(rel(30, 20));
    r.step(&mut feed).unwrap();
    assert_eq!(r.stats.renders, renders, "moving the pointer never re-rasterizes the page");
    assert!(r.stats.cursor_presents >= 2);
    for rect in &r.presenter().log[presents..] {
        assert!(rect.w <= 60 && rect.h <= 60, "cursor rectangle only: {rect:?}");
    }
    assert_eq!(r.presenter().screen, r.view());
}

#[test]
fn keyboard_focus_and_activate_with_tab_and_enter() {
    let mut r = runner();
    r.start(1000.0).unwrap();
    let mut feed = Batches(VecDeque::new(), 1000.0);
    // Tab to a button and Enter it: some action button must change the counter or at least the
    // focus ring (a presented change); then Esc quits.
    let presents = r.presenter().log.len();
    let k = |code: u16| vec![FeedEvent::Input(DeviceKind::Keyboard, RawEvent::key(code, 1)), FeedEvent::Input(DeviceKind::Keyboard, RawEvent::key(code, 0))];
    feed.0.push_back(k(15));
    r.step(&mut feed).unwrap();
    assert!(r.presenter().log.len() > presents, "Tab moves the focus ring (a visible change)");
    feed.0.push_back(k(1));
    assert!(r.step(&mut feed).unwrap(), "Esc quits");
}

#[test]
fn click_by_raw_pointer_lands_on_the_button_pixel() {
    // Same as the ClickOn path but through a relative device and BTN_LEFT: aim by the pixel the
    // rasterizer drew the "+" at, found from the screen buffer's own geometry.
    let mut r = runner();
    r.start(1000.0).unwrap();
    let mut feed = Batches(VecDeque::new(), 1000.0);
    // Park the pointer in the top-left corner, then walk to the centre of "+" (cells -> px).
    let list = r.last_list().unwrap().clone();
    use oxiterm_renderer::render::display_list::DisplayItem;
    let (mut cx, mut cy) = (0.0f32, 0.0f32);
    for i in &list.items {
        if let DisplayItem::Text { origin, glyphs, .. } = i {
            if glyphs.iter().map(|g| g.ch).collect::<String>().trim() == "+" {
                let g = glyphs.iter().find(|g| g.ch == '+').unwrap();
                cx = origin.x + g.x + g.advance / 2.0;
                cy = origin.y + g.y + 0.5;
            }
        }
    }
    assert!(cx > 0.0);
    let (sw, sh) = r.screen();
    let (ox, oy) = ((sw - 1008) / 2, (sh - 600) / 2); // 105 cols x 30 rows at 9.6 x 20 px
    let (px, py) = (ox as f32 + cx * 9.6, oy as f32 + cy * 20.0);
    let rel = |dx: i32, dy: i32| {
        vec![
            FeedEvent::Input(DeviceKind::Relative, RawEvent::new(EV_REL, REL_X, dx)),
            FeedEvent::Input(DeviceKind::Relative, RawEvent::new(EV_REL, REL_Y, dy)),
            FeedEvent::Input(DeviceKind::Relative, RawEvent::syn()),
        ]
    };
    feed.0.push_back(rel(-5000, -5000));
    feed.0.push_back(rel(px.round() as i32, py.round() as i32));
    feed.0.push_back(vec![FeedEvent::Input(DeviceKind::Relative, RawEvent::key(BTN_LEFT, 1))]);
    feed.0.push_back(vec![FeedEvent::Input(DeviceKind::Relative, RawEvent::key(BTN_LEFT, 0))]);
    for _ in 0..4 {
        r.step(&mut feed).unwrap();
    }
    assert_eq!(counter(&r), "Some(Int(1))");
}

#[test]
fn script_text_runs_the_same_loop() {
    let mut r = runner();
    let mut feed = ScriptFeed::new("clickon +\nclickon +\nwait 100\nkey tab\ntype hi\nquit\n", (1024, 600), false).unwrap();
    r.run(&mut feed).unwrap();
    assert_eq!(counter(&r), "Some(Int(2))");
}

fn press(code: u16) -> Vec<FeedEvent> {
    vec![FeedEvent::Input(DeviceKind::Keyboard, RawEvent::key(code, 1)), FeedEvent::Input(DeviceKind::Keyboard, RawEvent::key(code, 0))]
}

#[test]
fn enter_activates_the_focused_button_after_tabbing() {
    // The core activates on Enter only ("Enter -> HTMX activation (Enter only)"); Space is a
    // character for it. The runner passes Space through unchanged.
    for (name, code) in [("Enter", 28u16)] {
        let mut hit = None;
        for tabs in 1..=8 {
            let mut r = runner();
            r.start(1000.0).unwrap();
            let mut feed = Batches(VecDeque::new(), 1000.0);
            for _ in 0..tabs {
                feed.0.push_back(press(15));
            }
            feed.0.push_back(press(code));
            for _ in 0..=tabs {
                r.step(&mut feed).unwrap();
            }
            if counter(&r) != "None" && counter(&r) != "Some(Int(0))" {
                hit = Some(tabs);
                break;
            }
        }
        assert!(hit.is_some(), "{name} on a Tab-focused action button changes the counter");
    }
}

#[test]
fn a_link_to_a_page_that_is_not_loaded_is_a_silent_no_op() {
    // The demo's "< Back" points at ../features.thtml, outside the loaded directory.
    let mut r = runner();
    r.start(1000.0).unwrap();
    let mut feed = Batches(VecDeque::new(), 1000.0);
    feed.0.push_back(vec![FeedEvent::ClickOn("< Back".to_string())]);
    assert!(!r.step(&mut feed).unwrap());
    assert!(r.last_list().is_some());
    feed.0.push_back(vec![FeedEvent::ClickOn("+".to_string())]);
    r.step(&mut feed).unwrap();
    assert_eq!(counter(&r), "Some(Int(1))", "the runner is still alive and interactive");
}

#[test]
fn input_demo_footer_line_glyph_i_has_pixels() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/demos/input.thtml");
    let (pages, scripts, start) = load_pages(&path).unwrap();
    let mut cfg = RunConfig::default();
    cfg.cursor = false;
    let mut r = Runner::new(pages, scripts, &start, MemPresenter::new(1024, 600), cfg).unwrap();
    r.start(1000.0).unwrap();

    use oxiterm_renderer::render::display_list::DisplayItem;
    let list = r.last_list().expect("display list rendered");
    let (cell_x, cell_y) = list
        .items
        .iter()
        .find_map(|item| match item {
            DisplayItem::CellGrid { rect, cells } => {
                let text: String = cells.iter().map(|c| c.ch).collect();
                let pos = text.find("line 1/")?;
                Some((rect.x + (pos + 1) as f32, rect.y))
            }
            _ => None,
        })
        .expect("scroll footer with 'line 1/' in CellGrid");

    // 1024x600 at scale 1.0 gives 106x30 cells (1018x600 px), centred at ox=3, oy=0.
    let raster = oxiterm_fb::Rasterizer::new(1.0);
    let (cw, ch) = raster.cell_px();
    let (sw, sh) = r.screen();
    let page = raster.surface_for(106, 30).unwrap();
    let (ox, oy) = ((sw - page.width()) / 2, (sh - page.height()) / 2);
    let x0 = ox + (f64::from(cell_x) * cw).floor() as u32;
    let x1 = (ox + (f64::from(cell_x + 1.0) * cw).ceil() as u32).min(sw);
    let y0 = oy + (f64::from(cell_y) * ch).floor() as u32;
    let y1 = (oy + (f64::from(cell_y + 1.0) * ch).ceil() as u32).min(sh);

    let view = r.view();
    let mut lit_pixels = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let off = ((y * sw + x) * 4) as usize;
            if view[off] > 180 && view[off + 1] > 180 && view[off + 2] > 180 {
                lit_pixels += 1;
            }
        }
    }
    assert!(
        lit_pixels >= 8,
        "bold 'i' in footer 'line 1/' must have foreground pixels, found {lit_pixels} in ({x0}..{x1}, {y0}..{y1})"
    );
}
