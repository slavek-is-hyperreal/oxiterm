//! Stage 7.6: media in local mode (the core in the browser, `native-media` off).
//!
//! Local mode has no file system: SVG/PNG/Lottie are shown by the browser from a DOM overlay (the
//! session emits `0xE0` asset requests and `0x21` coordinates), the Rive toggle is drawn by the
//! core as cells, and a diagram is drawn by the core from a `.mmd` the page fetched and mounted.
#![cfg(feature = "local")]

use oxiterm_renderer::render::display_list::{DisplayItem, DisplayList};
use oxiterm_web::local::{hash_path, LocalConfig, LocalSession};

const MEDIA: &str = include_str!("../../examples/demos/media.thtml");
const DIAGRAM: &str = include_str!("../../examples/demos/diagram.thtml");
const FLOW: &str = include_str!("../../examples/assets/flow.mmd");

fn session(start: &str) -> LocalSession {
    let pages = vec![("demos/media.thtml".to_string(), MEDIA.to_string()), ("demos/diagram.thtml".to_string(), DIAGRAM.to_string())];
    let cfg = LocalConfig { start_page: start.into(), cols: 98, rows: 28, mobile: false, actions: false, app_token: String::new() };
    LocalSession::new(&cfg, pages, 0.0).unwrap()
}

/// Every message of the side channel, split by tag.
fn messages(s: &mut LocalSession) -> Vec<Vec<u8>> {
    s.take_messages()
}

fn requests(msgs: &[Vec<u8>]) -> Vec<(u64, String)> {
    msgs.iter()
        .filter(|m| m[0] == 0xE0)
        .map(|m| (u64::from_le_bytes(m[1..9].try_into().unwrap()), String::from_utf8(m[9..].to_vec()).unwrap()))
        .collect()
}

fn coords(msgs: &[Vec<u8>]) -> Vec<u64> {
    msgs.iter().filter(|m| m[0] == 0x21 && m.len() >= 17).map(|m| u64::from_le_bytes(m[1..9].try_into().unwrap())).collect()
}

fn grid_text(list: &DisplayList) -> String {
    let mut out = String::new();
    for item in &list.items {
        if let DisplayItem::CellGrid { cells, .. } = item {
            out.extend(cells.iter().map(|c| c.ch));
            out.push('\n');
        }
    }
    out
}

#[test]
fn media_page_asks_for_every_browser_shown_asset_and_positions_it() {
    let mut s = session("demos/media.thtml");
    s.pump(0.0);
    let msgs = messages(&mut s);
    let req = requests(&msgs);
    let want = [("../assets/mascot.svg", "assets/mascot.svg"), ("../assets/logo.jpg", "assets/logo.jpg"), ("../assets/bell.json", "assets/bell.json")];
    for (_, rel) in want {
        assert!(req.contains(&(hash_path(rel), rel.to_string())), "no 0xE0 request for {rel}: {req:?}");
    }
    // A `.riv` is fetched too (the page may play it with the Rive runtime once it is mounted and
    // validated); the stub `toggle.riv` never is, so the widget stays drawn by the core.
    assert!(req.contains(&(hash_path("assets/toggle.riv"), "assets/toggle.riv".to_string())), "{req:?}");
    let c = coords(&msgs);
    for (src, rel) in want {
        assert!(c.contains(&hash_path(rel)), "no 0x21 position for {src}");
    }
    assert!(!c.contains(&hash_path("assets/toggle.riv")));
}

#[test]
fn rive_toggle_is_drawn_as_cells_and_toggles_on_click() {
    let mut s = session("demos/media.thtml");
    s.pump(0.0);
    let list = s.last_list().expect("a frame");
    // The toggle track is (35,35,35) half-block cells; nothing else on the page is.
    let track = oxiterm_proto::style::AnsiColor::TrueColor(35, 35, 35);
    let count = |l: &DisplayList, c: oxiterm_proto::style::AnsiColor| {
        l.items
            .iter()
            .map(|i| match i {
                DisplayItem::CellGrid { cells, .. } => cells.iter().filter(|g| matches!(g.ch, '▀' | '▄' | '█') && (g.fg == c || g.bg == c)).count(),
                _ => 0,
            })
            .sum::<usize>()
    };
    assert!(count(&list, track) >= 6, "toggle not drawn in the display list");
    let blue = oxiterm_proto::style::AnsiColor::TrueColor(0, 120, 255);
    assert_eq!(count(&list, blue), 0);

    // Find the widget: the first cell whose press changes the picture to blue.
    let mut t = 100.0;
    'scan: for row in 0..28u16 {
        for col in 60..98u16 {
            let (px, py) = (f32::from(col) + 0.5, f32::from(row) + 0.5);
            for action in [0u8, 1] {
                let mut p = vec![0x03];
                p.extend_from_slice(&px.to_le_bytes());
                p.extend_from_slice(&py.to_le_bytes());
                p.extend_from_slice(&[0, action, 0]);
                s.input(&p, t);
            }
            t += 400.0;
            s.pump(t);
            if let Some(l) = s.last_list() {
                if count(&l, blue) > 0 {
                    break 'scan;
                }
            }
        }
    }
    assert!(count(&s.last_list().unwrap(), blue) > 0, "clicking the toggle must turn the track blue");
}

#[test]
fn diagram_is_requested_mounted_and_drawn_by_the_core() {
    let mut s = session("demos/diagram.thtml");
    s.pump(0.0);
    let msgs = messages(&mut s);
    let req = requests(&msgs);
    assert!(req.contains(&(hash_path("assets/flow.mmd"), "assets/flow.mmd".to_string())), "{req:?}");
    // Before the file arrives the box is quiet: no placeholder, no diagram.
    let before = grid_text(&s.last_list().unwrap());
    assert!(!before.contains("5 nodes") && !before.contains("brak grafiki"), "{before}");
    // Refused names are not mounted.
    assert!(!s.mount_asset("../x.mmd", b"flowchart TD\nA-->B"));
    assert!(!s.mount_asset("/etc/passwd", b"x"));
    // The page fetched it: mount, pump, drawn.
    assert!(s.mount_asset("assets/flow.mmd", FLOW.as_bytes()));
    s.pump(50.0);
    let after = grid_text(&s.last_list().unwrap());
    assert!(after.contains("Architektura OxiTerm") && after.contains("5 nodes, 4 edges"), "{after}");
}

const RIVE: &str = include_str!("../../examples/demos/rive.thtml");
const SAMPLES: [(&str, &[u8]); 4] = [
    ("light_switch.riv", include_bytes!("../../examples/assets/rive/light_switch.riv")),
    ("juice.riv", include_bytes!("../../examples/assets/rive/juice.riv")),
    ("death_knight.riv", include_bytes!("../../examples/assets/rive/death_knight.riv")),
    ("off_road_car.riv", include_bytes!("../../examples/assets/rive/off_road_car.riv")),
];

/// The JSON tail of the `0x21` position of `rel` (None: no position message, or no tail).
fn rive_tail(msgs: &[Vec<u8>], rel: &str) -> Option<serde_json::Value> {
    let h = hash_path(rel);
    msgs.iter()
        .rev()
        .find(|m| m[0] == 0x21 && m.len() >= 17 && u64::from_le_bytes(m[1..9].try_into().unwrap()) == h)
        .and_then(|m| serde_json::from_slice(m.get(17..)?).ok())
}

#[test]
fn rive_page_is_requested_validated_mounted_and_driven_by_page_keys() {
    let pages = vec![("demos/rive.thtml".to_string(), RIVE.to_string())];
    let cfg = LocalConfig { start_page: "demos/rive.thtml".into(), cols: 98, rows: 28, mobile: false, actions: false, app_token: String::new() };
    let mut s = LocalSession::new(&cfg, pages, 0.0).unwrap();
    s.pump(0.0);
    let msgs = messages(&mut s);
    let req = requests(&msgs);
    for (name, _) in SAMPLES {
        let rel = format!("assets/rive/{name}");
        assert!(req.contains(&(hash_path(&rel), rel.clone())), "no 0xE0 request for {rel}: {req:?}");
        assert!(rive_tail(&msgs, &rel).is_none(), "{rel}: positioned before it was mounted");
    }
    // Refused files are never mounted: wrong magic, truncated, over the 4 MiB cap.
    assert!(!s.mount_asset("assets/rive/light_switch.riv", b"RIVE-STUB-01"));
    assert!(!s.mount_asset("assets/rive/light_switch.riv", &SAMPLES[0].1[..6]));
    assert!(!s.mount_asset("assets/rive/light_switch.riv", &vec![b'R'; 5 << 20]));
    assert!(!s.mount_asset("../x.riv", SAMPLES[0].1));
    for (name, bytes) in SAMPLES {
        assert!(s.mount_asset(&format!("assets/rive/{name}"), bytes), "{name}");
    }
    s.pump(50.0);
    let msgs = messages(&mut s);
    let sw = rive_tail(&msgs, "assets/rive/light_switch.riv").expect("switch positioned");
    assert_eq!(sw["s"], "Switch");
    assert_eq!(sw["f"], "contain");
    assert!(sw.get("i").is_none(), "no key set yet: {sw}");
    let knight = rive_tail(&msgs, "assets/rive/death_knight.riv").expect("knight positioned");
    assert_eq!((knight["a"].as_str(), knight["s"].as_str()), (Some("MC Main Artboard"), Some("State Machine 1")));
    assert_eq!(rive_tail(&msgs, "assets/rive/juice.riv").unwrap()["m"], "walk");
    // The toggle widget is no longer drawn into the cells under the animations.
    let track = oxiterm_proto::style::AnsiColor::TrueColor(35, 35, 35);
    let widget_cells = |l: &DisplayList| {
        l.items
            .iter()
            .map(|i| match i {
                DisplayItem::CellGrid { cells, .. } => cells.iter().filter(|g| matches!(g.ch, '▀' | '▄' | '█') && (g.fg == track || g.bg == track)).count(),
                _ => 0,
            })
            .sum::<usize>()
    };
    assert_eq!(widget_cells(&s.last_list().unwrap()), 0, "the procedural toggle must not be drawn under the Rive overlay");

    // Page keys drive the inputs; a reserved or password key never does.
    {
        let sess = &s.event_loop().session;
        let mut st = sess.state.write();
        st.set("lamp".to_string(), oxiterm_core::state::StateValue::Bool(true));
        st.set("moving".to_string(), oxiterm_core::state::StateValue::Bool(true));
        st.set("dir".to_string(), oxiterm_core::state::StateValue::Int(2));
    }
    s.pusher().push(oxiterm_proto::input::InputEvent::StatePatched);
    s.pump(100.0);
    let msgs = messages(&mut s);
    assert_eq!(rive_tail(&msgs, "assets/rive/light_switch.riv").unwrap()["i"], serde_json::json!({ "On": true }));
    assert_eq!(rive_tail(&msgs, "assets/rive/death_knight.riv").unwrap()["i"], serde_json::json!({ "isMoving": true, "Direction": 2 }));
}

#[test]
fn scrollable_local_page_sends_viewport_clip_excluding_scroll_bar() {
    let page = r#"<box style="width: 80; flex-direction: column;">
        <box style="height: 20;"><text>top</text></box>
        <img src="assets/bell.json" style="width: 16; height: 8;" />
        <box style="height: 20;"><text>bottom</text></box>
    </box>"#;
    let pages = vec![("index.thtml".to_string(), page.to_string())];
    let cfg = LocalConfig { start_page: "index.thtml".into(), cols: 80, rows: 24, mobile: false, actions: false, app_token: String::new() };
    let mut s = LocalSession::new(&cfg, pages, 0.0).unwrap();
    s.pump(0.0);
    let msgs = messages(&mut s);
    let bell_hash = hash_path("assets/bell.json");
    let coord = msgs
        .iter()
        .rev()
        .find(|m| m[0] == 0x21 && m.len() >= 17 && u64::from_le_bytes(m[1..9].try_into().unwrap()) == bell_hash)
        .expect("0x21 coordinate for bell.json");
    let row = i16::from_le_bytes(coord[11..13].try_into().unwrap());
    assert_eq!(row, 20);
    let tail: serde_json::Value = serde_json::from_slice(&coord[17..]).expect("clip JSON tail");
    assert_eq!(tail["c"], serde_json::json!([0, 0, 80, 23]));
}
