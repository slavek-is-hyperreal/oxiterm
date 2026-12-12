#![allow(clippy::too_many_lines)]
//! F3 (8.4): the channel and isolate operations are `async fn` members of the IDL, so `OxiScript` code can
//! `await` a send, a receive and an isolate start (`send_async`, `recv_async`, `start_async`,
//! `start2_async`, `start_supervised_async`); the expanded `*_begin` / `recv_take` / `op_cancel` names are
//! hidden, the synchronous members (`try_send`, `close`, `channel`, `failure_report`) stay.
use oxiscript_abi::idl;
use oxiscript_check::*;

fn opts() -> CheckOptions {
    let mut v = Vec::new();
    for src in [idl::EXAMPLE_LOG_IDL, idl::TX_IDL, idl::RX_IDL, idl::ISO_IDL] {
        v.extend(idl::parse(src).expect("idl"));
    }
    CheckOptions { hosts: v, ..CheckOptions::default() }
}

fn errs(src: &str) -> Vec<String> {
    let c = check_source(src, &opts());
    c.diagnostics.iter().filter(|d| d.code.starts_with("OXS-E")).map(|d| d.code.to_string()).collect()
}

fn ok(src: &str) {
    let e = errs(src);
    assert!(e.is_empty(), "{e:?}\n{src}");
}

fn has(src: &str, code: &str) {
    let e = errs(src);
    assert!(e.iter().any(|c| c == code), "want {code}, got {e:?}\n{src}");
}

#[test]
fn a_channel_send_and_receive_can_be_awaited() {
    ok(r#"import { Tx } from "host:tx";
import { Rx } from "host:rx";

async function produce(tx: Tx, n: i32): Result<i32, i32> {
  for (const i of range(0, n)) {
    await tx.send_async([i as u8, 1, 2])?;
  }
  tx.close()?;
  return Ok(n);
}

async function consume(rx: Rx): Result<i32, i32> {
  let total: i32 = 0;
  for (const i of range(0, 1000)) {
    const item = await rx.recv_async();
    switch (item.kind) {
      case "ok":
        total = total + (item.value.length as i32);
      case "err":
        // 20 = the end of the stream, 19 = the sending isolate stopped, anything else is a failure
        if (item.error === 20) {
          return Ok(total);
        }
        return Err(item.error);
    }
  }
  return Ok(total);
}
"#);
}

#[test]
fn an_isolate_start_can_be_awaited_plain_two_ends_and_supervised() {
    ok(r#"import { Iso, Chan } from "host:iso";

async function run(iso: Iso): Result<i32, i32> {
  const a: Chan = iso.channel(4)?;
  const b: Chan = iso.channel_with_length(2, 10)?;
  const r1 = await iso.start_async(0, a, 0, 100)?;
  const r2 = await iso.start2_async(1, a, 1, b, 0, 7)?;
  const r3 = await iso.start_supervised_async(2, b, 1, 0)?;
  return Ok(r1 + r2 + r3);
}

async function supervise(iso: Iso, c: Chan): Result<string, i32> {
  const r = await iso.start_supervised_async(2, c, 1, 0);
  switch (r.kind) {
    case "ok":
      return Ok("done");
    case "err":
      // the stop is the status; the isolate path and the report are pulled by the id in the completion value
      const report = iso.failure_report(0)?;
      return Ok(report);
  }
}
"#);
}

#[test]
fn the_member_is_pending_and_needs_await_like_any_async_member() {
    has(
        r#"import { Tx } from "host:tx";

async function f(tx: Tx): i32 {
  const r: Result<void, i32> = tx.send_async([1]);
  return 0;
}
"#,
        "OXS-E0100",
    );
    has(
        r#"import { Tx } from "host:tx";

function f(tx: Tx): Result<void, i32> {
  return await tx.send_async([1]);
}
"#,
        "OXS-E0800",
    );
    has(
        r#"import { Rx } from "host:rx";

async function f(rx: Rx): void {
  rx.recv_async();
}
"#,
        "OXS-E0802",
    );
    // the error type of an awaited operation is the host status (i32): `?` into a string error is refused
    has(
        r#"import { Tx } from "host:tx";

async function f(tx: Tx): Result<void, string> {
  await tx.send_async([1])?;
  return Ok(undefined_value());
}
"#,
        "OXS-E0104",
    );
}

#[test]
fn the_expanded_abi_names_are_hidden_and_the_synchronous_members_stay() {
    for (src, what) in [
        (r#"import { Tx } from "host:tx";

function f(tx: Tx): void {
  tx.send_begin([1], 0);
}
"#, "send_begin"),
        (r#"import { Rx } from "host:rx";

function f(rx: Rx): void {
  rx.recv_take(0);
}
"#, "recv_take"),
        (r#"import { Rx } from "host:rx";

function f(rx: Rx): void {
  rx.op_cancel(0);
}
"#, "op_cancel"),
        (r#"import { Iso } from "host:iso";

function f(iso: Iso): void {
  iso.start_supervised_begin(0, 0, 0, 0, 0);
}
"#, "start_supervised_begin"),
    ] {
        has(src, "OXS-E0108");
        let _ = what;
    }
    ok(r#"import { Tx } from "host:tx";
import { Iso } from "host:iso";

function f(tx: Tx, iso: Iso): Result<i32, i32> {
  tx.try_send([1, 2, 3])?;
  tx.close()?;
  const c = iso.channel(2)?;
  const pulled = iso.failure_isolate(0);
  return Ok(0);
}
"#);
}
