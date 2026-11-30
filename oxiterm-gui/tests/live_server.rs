//! Stage 5.4 gate, headless layer: the native input path against a live local server.
//!
//! The same counter trace as `oxiterm-server/tests/traces/counter-gui.txt` (initial frame, `+`, `+`,
//! `-`, clear), but driven through `Client` exactly as the winit window drives it: physical
//! pixel positions at two DPI scales, converted once by the cell size. Click points are computed
//! from the node rects of the display list that was received, never hard-coded.

mod common;

use std::time::Duration;

use oxiterm_gui::client::{find_text, texts, Client};
use oxiterm_gui::input::{Key, Mods};
use oxiterm_renderer::render::display_list::DisplayItem;

use common::{start_server, wait_for};

const T: Duration = Duration::from_secs(15);
/// Logical window size of the test window (fits the 1280x800 Xvfb screen at scale 1.5 only
/// partly, the headless client does not care).
const LOGICAL: (u32, u32) = (900, 560);

fn connect(port_url: &str, scale: f64) -> Client {
    let phys = ((f64::from(LOGICAL.0) * scale) as u32, (f64::from(LOGICAL.1) * scale) as u32);
    Client::connect(port_url, Some("demos/counter.thtml"), phys, scale, || {}).expect("connect")
}

fn value_text(c: &Client) -> Option<String> {
    // the bound counter value sits in its own Text item between "Current value:" and the buttons
    let l = c.list()?;
    let t = texts(l);
    let i = t.iter().position(|s| s.contains("Current value"))?;
    t.get(i + 1).map(|s| s.trim().to_string())
}

fn click_text(c: &mut Client, needle: &str) {
    let (_, r) = find_text(c.list().unwrap(), needle).unwrap_or_else(|| panic!("no text {needle:?}"));
    let (px, py) = c.rect_centre_px(r);
    c.click_at(px, py);
}

fn counter_trace(scale: f64) {
    let srv = start_server("demos/counter.thtml");
    let mut c = connect(&srv.url(), scale);
    wait_for(&mut c, "initial frame", T, |l| find_text(l, "  +  ").is_some());
    assert_eq!(c.grid(), common_grid(scale));
    // the grid fills the window: 900 / 9.6 = 93 columns at 1.0, 1350 / 14.4 = 93 at 1.5
    assert_eq!(c.grid().0, 93, "scale {scale}");

    let start = value_text(&c);
    eprintln!("scale {scale}: initial value text {start:?}, grid {:?}", c.grid());

    click_text(&mut c, "  +  ");
    wait_for(&mut c, "after +", T, |l| texts(l).iter().any(|s| s.trim() == "1"));
    click_text(&mut c, "  +  ");
    wait_for(&mut c, "after ++", T, |l| texts(l).iter().any(|s| s.trim() == "2"));
    click_text(&mut c, "  −  ");
    wait_for(&mut c, "after -", T, |l| texts(l).iter().any(|s| s.trim() == "1"));
    click_text(&mut c, "  x  ");
    wait_for(&mut c, "after clear", T, |l| {
        let t = texts(l);
        t.iter().any(|s| s.trim() == "0") && !t.iter().any(|s| s.trim() == "1")
    });
}

fn common_grid(scale: f64) -> (u16, u16) {
    oxiterm_gui::client::grid_for(
        (f64::from(LOGICAL.0) * scale) as u32,
        (f64::from(LOGICAL.1) * scale) as u32,
        scale,
    )
}

#[test]
fn counter_demo_is_usable_at_scale_1_0() {
    counter_trace(1.0);
}

#[test]
fn counter_demo_is_usable_at_scale_1_5() {
    counter_trace(1.5);
}

/// A click that misses every button (the page margin and the right-hand description panel) must
/// not change the counter, and a click on `+` lands on the `+` node, not on its neighbours.
#[test]
fn clicks_hit_the_right_nodes() {
    for scale in [1.0, 1.5] {
        let srv = start_server("demos/counter.thtml");
        let mut c = connect(&srv.url(), scale);
        wait_for(&mut c, "initial frame", T, |l| find_text(l, "  +  ").is_some());

        // The three buttons are different nodes with different node ids.
        let (n_dec, _) = find_text(c.list().unwrap(), "  −  ").unwrap();
        let (n_inc, _) = find_text(c.list().unwrap(), "  +  ").unwrap();
        let (n_clr, _) = find_text(c.list().unwrap(), "  x  ").unwrap();
        assert!(n_dec != n_inc && n_inc != n_clr && n_dec != n_clr);

        // a click on description text and on the page margin does nothing
        let (_, r) = oxiterm_gui::client::find_text_containing(c.list().unwrap(), "number += 1").unwrap();
        let (px, py) = c.rect_centre_px(r);
        c.click_at(px, py);
        // the server's input throttle drops events that arrive back to back: pace like a user
        std::thread::sleep(Duration::from_millis(400));
        c.click_at(1.0, 1.0);
        std::thread::sleep(Duration::from_millis(400));
        // then + once: the value goes up by exactly one
        click_text(&mut c, "  +  ");
        wait_for(&mut c, "one increment", T, |l| texts(l).iter().any(|s| s.trim() == "1"));
        std::thread::sleep(Duration::from_millis(300));
        c.pump();
        let t = texts(c.list().unwrap());
        assert!(t.iter().any(|s| s.trim() == "1") && !t.iter().any(|s| s.trim() == "2"), "scale {scale}: {t:?}");
    }
}

/// Tab moves the focus (a new frame arrives), the wheel and hover reach the server without
/// breaking the session, and the connection stays open.
#[test]
fn tab_hover_wheel_keep_the_session_alive() {
    let srv = start_server("demos/counter.thtml");
    let mut c = connect(&srv.url(), 1.0);
    wait_for(&mut c, "initial frame", T, |l| find_text(l, "  +  ").is_some());
    let frames = c.frames();
    c.key(Key::Tab, Mods::default());
    wait_for(&mut c, "frame after Tab", T, |_| true);
    let deadline = std::time::Instant::now() + T;
    while c.frames() == frames {
        c.pump();
        assert!(std::time::Instant::now() < deadline, "Tab produced no frame");
        std::thread::sleep(Duration::from_millis(10));
    }
    let (_, r) = find_text(c.list().unwrap(), "  +  ").unwrap();
    let (px, py) = c.rect_centre_px(r);
    c.cursor_moved(px, py, Mods::default());
    std::thread::sleep(Duration::from_millis(40));
    c.cursor_moved(px + 40.0, py, Mods::default());
    c.wheel(-1.0, Mods::default());
    c.cursor_left();
    std::thread::sleep(Duration::from_millis(300));
    c.pump();
    assert!(c.closed().is_none());
    // and a click still works afterwards
    click_text(&mut c, "  +  ");
    wait_for(&mut c, "increment after hover/wheel", T, |l| {
        l.items.iter().any(|i| matches!(i, DisplayItem::Text { .. })) && texts(l).iter().any(|s| s.trim() == "1")
    });
}

/// Resizing sends a new grid; the layout follows and clicks still land (window resize + DPI change
/// on a live connection).
#[test]
fn resize_and_scale_change_on_a_live_connection() {
    let srv = start_server("demos/counter.thtml");
    let mut c = connect(&srv.url(), 1.0);
    wait_for(&mut c, "initial frame", T, |l| find_text(l, "  +  ").is_some());
    assert_eq!(c.grid().0, 93);
    // the window moves to a 1.5x screen: same logical size, 1.5x the physical pixels
    assert!(c.resize((1350, 840), 1.5));
    assert_eq!(c.grid(), (93, 28));
    // the server re-lays the page for the new height; a click at the new mapping still hits `+`
    std::thread::sleep(Duration::from_millis(400));
    wait_for(&mut c, "frame after resize", T, |l| find_text(l, "  +  ").is_some());
    click_text(&mut c, "  +  ");
    wait_for(&mut c, "increment at scale 1.5 after the switch", T, |l| texts(l).iter().any(|s| s.trim() == "1"));
}

/// The `oxiterm-reader` start page in the native client: the page is the reader's own template (feed
/// buttons filled in like `render_index` does), the server is the same web server; click the URL
/// field, type with the keyboard, see the text, Tab moves focus. (The reader's network actions need
/// the reader process and the internet and are not part of this test.)
#[test]
fn reader_start_page_takes_clicks_and_typing() {
    let tpl = std::fs::read_to_string(common::examples_dir().join("../apps/oxiterm-reader/templates/index.thtml")).unwrap();
    let feeds = r##"<box class="btn" style="width: 18; border-color: #c084fc;" event-htmx="rss:0"><text style="fg: #c084fc; height: 1;">Feed one</text></box>"##;
    let dir = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, std::path::PathBuf::from).join(format!("oxigui_reader_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let page = dir.join("index.thtml");
    std::fs::write(&page, tpl.replace("{{FEEDS}}", feeds)).unwrap();
    let srv = common::start_server_file(page);

    for scale in [1.0, 1.5] {
        let phys = ((900.0 * scale) as u32, (560.0 * scale) as u32);
        let mut c = Client::connect(&srv.url(), None, phys, scale, || {}).unwrap();
        wait_for(&mut c, "reader start page", T, |l| find_text(l, "Read any page (URL):").is_some());
        // click the URL field (its placeholder is drawn inside it), then type
        let l = c.list().unwrap();
        // the input is a cell grid drawn right below its label: three rows, 62 columns wide
        let (_, lab) = find_text(l, "Read any page (URL):").expect("label");
        let field = oxiterm_renderer::render::display_list::RectF { x: lab.x, y: lab.y + 1.0, w: 20.0, h: 3.0 };
        let (px, py) = c.rect_centre_px(field);
        c.click_at(px, py);
        std::thread::sleep(Duration::from_millis(300));
        for ch in "oxi".chars() {
            c.key(Key::Char(ch), Mods::default());
            std::thread::sleep(Duration::from_millis(80));
        }
        wait_for(&mut c, "typed text visible", T, |l| oxiterm_gui::client::all_text(l).contains("oxi"));
    }
}
