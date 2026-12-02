//! BAD ACTOR round of stage 8.Draw (`host:canvas@1` capability). See `docs/stages/8.Draw/bad-actor.md`.

#![allow(clippy::doc_markdown)]

use oxiscript_runtime::capability::InstanceCtx;
use oxiscript_runtime::caps::canvas::{CanvasHandle, CanvasProvider};
use oxiscript_runtime::{Capability, CapabilityProvider, Value};

fn on_frame(p: &CanvasProvider, c: &mut Box<dyn Capability>, closure: i32) {
    let f = p.interface().fns.iter().find(|f| f.name == "on_frame").unwrap();
    c.call(f, &[Value::I32(closure)]).unwrap();
}

/// D-02: the frame counter belongs to the program. A new instance (a hot reload, or the same page
/// visited again) that registers its frame callback starts at frame 0 like the playground and
/// `oxi run`; before the fix it continued from the old program's count (and inherited its queue).
#[test]
fn d02_a_new_program_starts_at_frame_zero() {
    let h = CanvasHandle::new(8, 8).unwrap();
    let p = CanvasProvider::new(h.clone());
    let ctx = InstanceCtx { namespace: "t".into(), seed: 0 };
    let mut first = p.instantiate(&ctx);
    on_frame(&p, &mut first, 5);
    for _ in 0..3 {
        assert!(h.request_frame());
        assert_eq!(first.take_events(8).len(), 1);
    }
    // a newer instance takes the callback while the old one still lives (a successful hot reload)
    h.request_frame();
    h.request_frame(); // two frames queued for the old program
    on_frame(&p, &mut first, 6); // the old program replaced its callback: closure 5 waits for release
    let mut second = p.instantiate(&ctx);
    on_frame(&p, &mut second, 9);
    assert!(second.take_releases(8).is_empty(), "the old program's closure 5 must not be released in the new instance");
    drop(first);
    assert!(second.take_events(8).is_empty(), "frames queued for the old program are not delivered to the new one");
    assert!(h.request_frame());
    let ev = second.take_events(8);
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].args, vec![Value::I64(0)], "the new program's first frame is frame 0");
}
