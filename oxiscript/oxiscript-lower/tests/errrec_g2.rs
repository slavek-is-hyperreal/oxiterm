#![allow(clippy::pedantic, clippy::needless_raw_string_hashes)]
//! G2 (8.4): the error record of an awaited host member (`iso.start_supervised_async` ->
//! `Result<i32, IsolateFailed>`) built by the lowering from the completion, against a scripted `host:iso`
//! capability: a failure with pulls (one of them longer than the first 64-byte buffer), a success, a start
//! the host refuses, and a failure whose id nobody knows (every pull is `Denied`). The debug runtime counts
//! the objects alive at the end: the record, its strings and the `Err` must all have been released.
mod common;
use oxiscript_abi::idl::{self, IdlFn, Interface};
use oxiscript_lower::{compile_source, Options};
use oxiscript_runtime::caps::log::{LogLimits, LogProvider, LogSink};
use oxiscript_runtime::capability::InstanceCtx;
use oxiscript_runtime::{CallbackEvent, Capability, CapabilityProvider, Grants, Host, HostError, Limits, Value};
use std::collections::VecDeque;
use std::sync::Arc;

struct FakeIsoProvider {
    itf: Interface,
}

impl CapabilityProvider for FakeIsoProvider {
    fn interface(&self) -> &Interface {
        &self.itf
    }
    fn instantiate(&self, _ctx: &InstanceCtx) -> Box<dyn Capability> {
        Box::new(FakeIso::default())
    }
}

struct Op {
    handle: u32,
    closure: u32,
    status: i32,
    value: i32,
    inflight: bool,
}

#[derive(Default)]
struct FakeIso {
    next: u32,
    ops: Vec<Op>,
    finished: Vec<u32>,
    releases: VecDeque<u32>,
}

const LONG_MESSAGE: usize = 200;

impl Capability for FakeIso {
    fn call(&mut self, func: &IdlFn, args: &[Value]) -> Result<Option<Value>, HostError> {
        let i = |n: usize| match args.get(n) {
            Some(Value::I32(v)) => *v,
            other => panic!("{}: argument {n} is {other:?}", func.name),
        };
        match func.name.as_str() {
            "channel" => Ok(Some(Value::I32(1))),
            "start_supervised_begin" => {
                let (entry, arg, cb) = (i(0), i(3), i(4) as u32);
                let (status, value) = match entry {
                    0 => (16, 7),
                    1 => (0, arg + 1),
                    // the host refuses the start; the begin still owns the closure
                    2 => {
                        self.releases.push_back(cb);
                        return Err(HostError::Status(22));
                    }
                    _ => (17, 99_999),
                };
                self.next += 1;
                self.ops.push(Op { handle: self.next, closure: cb, status, value, inflight: false });
                Ok(Some(Value::I32(self.next as i32)))
            }
            "failure_isolate" | "failure_name" | "failure_message" | "failure_log" | "failure_report" => {
                if i(0) != 7 {
                    return Err(HostError::Denied);
                }
                Ok(Some(Value::Str(match func.name.as_str() {
                    "failure_isolate" => "0.0".to_string(),
                    "failure_name" => "boom".to_string(),
                    "failure_message" => "m".repeat(LONG_MESSAGE),
                    "failure_log" => "choice.log".to_string(),
                    _ => "report".to_string(),
                })))
            }
            "op_cancel" => {
                let h = i(0) as u32;
                if let Some(p) = self.ops.iter().position(|o| o.handle == h) {
                    let o = self.ops.remove(p);
                    self.releases.push_back(o.closure);
                    return Ok(None);
                }
                if self.finished.contains(&h) {
                    return Ok(None);
                }
                Err(HostError::Denied)
            }
            other => Err(HostError::Trap(format!("fake iso: unexpected call {other}"))),
        }
    }

    fn take_events(&mut self, max: usize) -> Vec<CallbackEvent> {
        let mut out = Vec::new();
        for o in self.ops.iter_mut().filter(|o| !o.inflight).take(max) {
            o.inflight = true;
            out.push(CallbackEvent { callback: "Done".into(), closure: o.closure, args: vec![Value::I32(o.handle as i32), Value::I32(o.status), Value::I32(o.value)] });
        }
        out
    }

    fn is_event_valid(&mut self, ev: &CallbackEvent) -> bool {
        let Some(Value::I32(h)) = ev.args.first() else { return false };
        let h = *h as u32;
        match self.ops.iter().position(|o| o.handle == h && o.inflight) {
            Some(p) => {
                let o = self.ops.remove(p);
                self.releases.push_back(o.closure);
                self.finished.push(h);
                true
            }
            None => false,
        }
    }

    fn take_releases(&mut self, max: usize) -> Vec<u32> {
        let n = max.min(self.releases.len());
        self.releases.drain(..n).collect()
    }
}

const PROGRAM: &str = r#"import { Log } from "host:log";
import { Iso, IsolateFailed, FailureReason } from "host:iso";

function show(log: Log, e: IsolateFailed): void {
  log.write(2, `${e.reason as i32}|${e.path}|${e.name}|${e.message.byteLength}|${e.id}|${e.report ?? "null"}`);
}

async function go(log: Log, iso: Iso, entry: i32): void {
  const made = iso.channel(1);
  switch (made.kind) {
    case "err":
      log.write(4, "no channel");
    case "ok": {
      const r = await iso.start_supervised_async(entry, made.value, 0, 5);
      switch (r.kind) {
        case "ok":
          log.write(2, `ok ${r.value}`);
        case "err":
          show(log, r.error);
      }
    }
  }
}

export async function main(log: Log, iso: Iso): void {
  await go(log, iso, 0);
  await go(log, iso, 1);
  await go(log, iso, 2);
  await go(log, iso, 3);
  await go(log, iso, 0);
}
"#;

fn run(debug: bool) -> (Vec<String>, i32) {
    let mut ifs = common::interfaces();
    let iso = idl::parse(idl::ISO_IDL).unwrap();
    ifs.extend(iso.clone());
    let wasm = compile_source(PROGRAM, &ifs, &Options { target: common::test_target(), debug_runtime: debug, ..Options::default() }).unwrap_or_else(|e| panic!("{e}"));
    let host = Host::with_options(Limits::default(), common::test_host_options());
    let sink = LogSink::new(128);
    host.register(Arc::new(LogProvider::new(Arc::clone(&sink), LogLimits::default()))).unwrap();
    host.register(Arc::new(FakeIsoProvider { itf: iso.into_iter().next().unwrap() })).unwrap();
    let mut rt = host.instantiate(&wasm, Grants::all()).expect("instantiate");
    for _ in 0..200 {
        let stats = rt.pump().unwrap();
        let next = rt.tick(0).unwrap();
        if stats.released == 0 && stats.delivered == 0 && next < 0 {
            break;
        }
    }
    let live = rt.deinit().unwrap();
    (sink.lines().into_iter().map(|l| l.msg).collect(), live)
}

#[test]
fn the_failure_record_is_built_from_the_completion_and_nothing_leaks() {
    for debug in [false, true] {
        let (log, live) = run(debug);
        let long = LONG_MESSAGE;
        assert_eq!(
            log,
            [
                // a failure with every pull (the message is longer than the first 64-byte buffer)
                format!("16|0.0|boom|{long}|7|choice.log"),
                // success: the child's result
                "ok 6".to_string(),
                // the host refused the start: Refused (24), nothing pulled, id -1, no log
                "24|||0|-1|null".to_string(),
                // a stop whose failure the host does not know: the reason is still named, every pull is Denied
                "17|||0|99999|null".to_string(),
                format!("16|0.0|boom|{long}|7|choice.log"),
            ],
            "debug={debug}"
        );
        assert_eq!(live, 0, "the record, its strings or the Err leaked (debug={debug})");
    }
}
