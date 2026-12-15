#![allow(clippy::too_many_lines, clippy::format_push_string)]
//! 8.4 A4: the `async fn` members of host interfaces are seen as `name_async` (async methods of the
//! capability type) and the expanded `*_begin` / `*_take` / `op_cancel` members are hidden.
use oxiscript_abi::idl;
use oxiscript_check::*;

fn opts() -> CheckOptions {
    let mut v = Vec::new();
    for src in [idl::EXAMPLE_LOG_IDL, idl::NET_IDL, idl::PROC_IDL, idl::FS_IDL, idl::TIMER_IDL] {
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
fn await_net_recv_async_type_checks() {
    ok(r#"import { Net, Conn } from "host:net";

async function read_some(net: Net, conn: Conn): Result<i32, i32> {
  const n = await net.recv_async(conn, 65536, 5000)?;
  const bytes = net.chunk(conn)?;
  return Ok(n + (bytes.length as i32));
}
"#);
    // the awaited value is the `Result` of the blocking form: `?` unwraps it, the error is the i32 status
    ok(r#"import { Net, Conn } from "host:net";

async function f(net: Net): Result<Conn, i32> {
  const c = await net.connect_async(0, 1000)?;
  await net.write_async(c, [1, 2, 3], 1000)?;
  return Ok(c);
}
"#);
    has(
        r#"import { Net, Conn } from "host:net";

async function f(net: Net, c: Conn): Result<i32, string> {
  const n = await net.recv_async(c, 10, 10)?;
  return Ok(n);
}
"#,
        "OXS-E0104",
    );
}

#[test]
fn the_async_member_is_pending_and_needs_await_in_an_async_function() {
    // a call alone has type Pending<Result<i32, i32>>, not i32 or Result
    has(
        r#"import { Net, Conn } from "host:net";

async function f(net: Net, c: Conn): i32 {
  const n: Result<i32, i32> = net.recv_async(c, 10, 10);
  return 0;
}
"#,
        "OXS-E0100",
    );
    // `await` outside an async function is E0800
    has(
        r#"import { Net, Conn } from "host:net";

function f(net: Net, c: Conn): Result<i32, i32> {
  return await net.recv_async(c, 10, 10);
}
"#,
        "OXS-E0800",
    );
    // dropped (never awaited) Pending is the affine error of A2
    has(
        r#"import { Net, Conn } from "host:net";

async function f(net: Net, c: Conn): void {
  net.recv_async(c, 10, 10);
}
"#,
        "OXS-E0802",
    );
    // wrong argument types are ordinary type errors (the callback is not a parameter of the member)
    has(
        r#"import { Net, Conn } from "host:net";

async function f(net: Net, c: Conn): Result<i32, i32> {
  return await net.recv_async(c, 10);
}
"#,
        "OXS-E0107",
    );
}

#[test]
fn proc_fs_and_timer_members() {
    ok(r#"import { Proc, Run } from "host:proc";
import { Timer } from "host:timer";
import { Fs, Dir } from "host:fs";

async function go(p: Proc, t: Timer, fs: Fs, dir: Dir): Result<i32, i32> {
  const cmd = p.command(0)?;
  p.arg(cmd, "-l")?;
  const run = await p.run_async(cmd, 0)?;
  const code = p.exit_code(run)?;
  p.release(run)?;
  await t.sleep_async(10)?;
  await fs.write_file_async(dir, "a.txt", [104, 105])?;
  const data = await fs.read_async(dir, "a.txt", 0, 100)?;
  return Ok(code + (data.length as i32));
}
"#);
    // the value of read_async is the bytes themselves (the generated wrapper pulls them with the take, which the program never names)
    has(
        r#"import { Fs, Dir } from "host:fs";

async function go(fs: Fs, dir: Dir): Result<i32, i32> {
  const data = await fs.read_async(dir, "a.txt", 0, 100)?;
  const bytes = fs.read_take(0)?;
  return Ok(0);
}
"#,
        "OXS-E0108",
    );
}

#[test]
fn generated_members_are_hidden() {
    for call in ["net.recv_begin(c, 1, 1, cb)", "net.op_cancel(op)", "net.connect_begin(0, 1, cb)"] {
        has(
            &format!(
                r#"import {{ Net, Conn, Op, Done }} from "host:net";

function f(net: Net, c: Conn, op: Op, cb: Done): void {{
  const r = {call};
}}
"#
            ),
            "OXS-E0108",
        );
    }
    // the pre-A4 blocking members are all still there
    ok(r#"import { Net, Conn } from "host:net";

function f(net: Net, c: Conn): Result<i32, i32> {
  net.write(c, [1], 10)?;
  const n = net.recv(c, 10, 10)?;
  net.close(c)?;
  return Ok(n);
}
"#);
}

#[test]
fn the_host_signature_keeps_indices_and_lists_the_async_members() {
    let c = check_source(
        "import { Net } from \"host:net\";\nexport function f(n: Net): void {}\n",
        &opts(),
    );
    // `Net` is only built when imported
    let h = c.hosts.values().find(|h| h.module == "host:net").expect("host:net is known");
    let iface = idl::parse(idl::NET_IDL).unwrap().remove(0);
    // the interface's own functions come first, at the same indices as in the IDL
    for (i, f) in iface.fns.iter().enumerate() {
        assert_eq!(h.fns[i].0, f.name);
    }
    assert_eq!(h.asyncs.len(), 4);
    for a in &h.asyncs {
        assert!(a.index as usize >= iface.fns.len());
        assert_eq!(h.fns[a.index as usize].0, a.member);
        assert!(iface.find_fn(&a.begin).is_some());
    }
    assert!(h.hidden.iter().any(|n| n == "op_cancel"));
}
