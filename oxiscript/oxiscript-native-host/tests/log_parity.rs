#![allow(clippy::doc_markdown)]
//! `StreamLogProvider` (unbounded, drainable sink) must behave exactly like the real
//! `oxiscript_runtime::caps::log::LogProvider` for everything a guest can do: same sanitising, same cut of a
//! long line, same per-turn line and byte budget. The real provider is the oracle.

use oxiscript_native_host::{StreamLogProvider, StreamSink};
use oxiscript_runtime::capability::{InstanceCtx, Value};
use oxiscript_runtime::caps::log::{LogLimits, LogProvider, LogSink};
use oxiscript_runtime::CapabilityProvider;
use std::sync::Arc;

fn feed(p: &dyn CapabilityProvider, turns: &[Vec<(i32, String)>]) {
    let ctx = InstanceCtx { namespace: "t".into(), seed: 1 };
    let mut cap = p.instantiate(&ctx);
    let f = p.interface().fns[0].clone();
    for turn in turns {
        cap.begin_turn();
        for (lvl, msg) in turn {
            cap.call(&f, &[Value::I32(*lvl), Value::Str(msg.clone())]).unwrap();
        }
    }
}

#[test]
fn same_lines_as_the_real_provider_on_adversarial_input() {
    let nasty = [
        "plain".to_string(),
        "esc \u{1b}[31mred\u{1b}[0m nul \0 bell \u{7} del \u{7f} c1 \u{9b}".to_string(),
        "bidi \u{202e}x\u{2066} zwj a\u{200d}b zwnj c\u{200c}d ls \u{2028} bom \u{feff}".to_string(),
        "newline\nsecond\r\tTab".to_string(),
        "zażółć gęślą jaźń 😀 日本語".to_string(),
        "x".repeat(5000),
        "\u{1b}".repeat(2000),
        "é".repeat(700),
        String::new(),
    ];
    for limits in [LogLimits::default(), LogLimits { max_line: 16, max_lines_per_turn: 5, max_bytes_per_turn: 40 }, LogLimits { max_line: 1024, max_lines_per_turn: 3, max_bytes_per_turn: 2500 }] {
        let mut turns: Vec<Vec<(i32, String)>> = Vec::new();
        // a turn with every nasty string, a turn over the line budget, a turn over the byte budget, an empty turn
        turns.push(nasty.iter().enumerate().map(|(i, m)| (i32::try_from(i % 5).unwrap(), m.clone())).collect());
        turns.push((0..80).map(|i| (2, format!("line {i}"))).collect());
        turns.push((0..30).map(|_| (3, "y".repeat(1000))).collect());
        turns.push(vec![]);
        turns.push(nasty.iter().map(|m| (4, m.clone())).collect());
        let real_sink = LogSink::new(1_000_000);
        feed(&LogProvider::new(Arc::clone(&real_sink), limits), &turns);
        let mine = Arc::new(StreamSink::default());
        feed(&StreamLogProvider::new(Arc::clone(&mine), limits), &turns);
        let a: Vec<(u8, String)> = real_sink.lines().into_iter().map(|l| (l.level, l.msg)).collect();
        let b: Vec<(u8, String)> = mine.take().into_iter().map(|l| (l.level, l.msg)).collect();
        assert_eq!(a, b, "limits {limits:?}");
        assert!(!a.is_empty());
    }
}
