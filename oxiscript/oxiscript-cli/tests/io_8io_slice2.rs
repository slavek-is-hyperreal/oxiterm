//! Stage 8.IO slice 2: `host:proc@1` and `host:net@1` through the real `oxi` binary, and the
//! counter App Server written in OxiScript. Loopback and ephemeral ports only.
#![cfg(unix)]
#![allow(clippy::many_single_char_names, clippy::struct_field_names, clippy::cloned_ref_to_slice_refs, clippy::similar_names, clippy::doc_markdown, clippy::too_many_lines, clippy::needless_pass_by_value)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!("oxi-io2-test-{}-{}-{tag}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn oxi_cmd(args: &[&str], dir: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_oxi"));
    c.args(args).current_dir(dir).env("NO_COLOR", "1").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    c
}

fn oxi(args: &[&str], dir: &Path) -> Output {
    oxi_cmd(args, dir).output().unwrap()
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn world(tag: &str, src: &str) -> PathBuf {
    let w = tmp(tag);
    std::fs::write(w.join("main.oxs"), src).unwrap();
    w
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

// ---------------------------------------------------------------- host:proc

/// Runs program 0 with the arguments of `ARGS` (one per line of the table), logs what happened.
const PROC_PROGRAM: &str = r#"import { Log } from "host:log";
import { Proc } from "host:proc";
import { fromUtf8 } from "std/string";

function show(log: Log, proc: Proc, index: i32, args: string[], stdin: string): Result<i32, i32> {
  const cmd = proc.command(index)?;
  for (const a of args) {
    proc.arg(cmd, a)?;
  }
  if (stdin.byteLength > 0) {
    proc.stdin(cmd, stdin.bytes())?;
  }
  const run = proc.run(cmd, 0)?;
  const n = proc.stdout_size(run)?;
  const out = proc.stdout(run, 0, n)?;
  const text = fromUtf8(out);
  let shown = "?";
  switch (text.kind) {
    case "ok":
      shown = text.value;
    case "err":
      shown = "not utf8";
  }
  log.write(2, `exit=${proc.exit_code(run)?} outcome=${proc.outcome(run)?} truncated=${proc.truncated(run)?} out=[${shown}]`);
  proc.release(run)?;
  return Ok(0);
}

export function main(log: Log, proc: Proc): void {
  const names = proc.program_count();
  log.write(2, `programs=${names}`);
  const r = show(log, proc, 0, ARGS, STDIN);
  switch (r.kind) {
    case "ok":
      log.write(2, "done");
    case "err":
      log.write(4, `failed ${r.error}`);
  }
}
"#;

fn proc_src(args: &[&str], stdin: &str) -> String {
    let list: Vec<String> = args.iter().map(|a| format!("{a:?}")).collect();
    PROC_PROGRAM.replace("ARGS", &format!("[{}]", list.join(", "))).replace("STDIN", &format!("{stdin:?}"))
}

#[test]
fn a_program_runs_a_granted_command_and_reads_its_output() {
    let w = world("proc-ok", &proc_src(&["hello", "world"], ""));
    let o = oxi(&["run", "main.oxs", "--allow-proc=/bin/echo"], &w);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(stdout(&o), "programs=1\nexit=0 outcome=0 truncated=0 out=[hello world\\x0a]\ndone\n", "{}", text(&o));
    assert!(text(&o).contains("host:proc granted: /bin/echo"), "{}", text(&o));
    // stdin
    let w = world("proc-cat", &proc_src(&[], "from the program"));
    let o = oxi(&["run", "main.oxs", "--allow-proc=/bin/cat"], &w);
    assert!(stdout(&o).contains("out=[from the program]"), "{}", text(&o));
}

#[test]
fn without_a_grant_the_program_does_not_run_and_bad_grants_are_operator_errors() {
    let w = world("proc-ungranted", &proc_src(&[], ""));
    let o = oxi(&["run", "main.oxs"], &w);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    let t = text(&o);
    assert!(t.contains("OXS-E0400") && t.contains("host:proc@1") && t.contains("--allow-proc"), "{t}");
    assert!(stdout(&o).is_empty(), "the program must not have run: {t}");
    // the grants of the OTHER capabilities do not unlock it
    for flag in ["--allow-fs=.", "--allow-listen=127.0.0.1:9", "--allow-net=127.0.0.1:9"] {
        let o = oxi(&["run", "main.oxs", flag], &w);
        assert_eq!(o.status.code(), Some(2), "{flag}: {}", text(&o));
        assert!(stdout(&o).is_empty(), "{flag}");
    }
    // the program still checks and builds: the grant is the operator's, at run time
    assert_eq!(oxi(&["check", "main.oxs"], &w).status.code(), Some(0));
    assert_eq!(oxi(&["build", "main.oxs"], &w).status.code(), Some(0));
    std::fs::write(w.join("plain.txt"), "x").unwrap();
    for bad in ["--allow-proc=echo", "--allow-proc=./main.oxs", "--allow-proc=/nonexistent/prog", "--allow-proc=/bin", "--allow-proc=/bin/echo,,/bin/true", "--allow-proc=/bin/echo,/usr/bin/echo", "--allow-proc=", "--proc-timeout=0", "--proc-timeout=601", "--proc-max-output-kib=0", "--proc-env=1X"] {
        let args: Vec<&str> = if bad.starts_with("--allow-proc") { vec!["run", "main.oxs", bad] } else { vec!["run", "main.oxs", "--allow-proc=/bin/true", bad] };
        let o = oxi(&args, &w);
        assert_eq!(o.status.code(), Some(2), "{bad}: {}", text(&o));
        assert!(stdout(&o).is_empty(), "{bad}: {}", text(&o));
    }
    let o = oxi(&["run", "main.oxs", &format!("--allow-proc={}", w.join("plain.txt").display())], &w);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert!(text(&o).contains("not executable"), "{}", text(&o));
}

#[test]
fn a_manifest_cannot_grant_a_program() {
    let w = world("proc-manifest", &proc_src(&[], ""));
    std::fs::write(w.join("oxi.toml"), "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2026\"\nneeds = [\"host:log@1\", \"host:proc@1\"]\n[grants]\nproc = [\"/bin/echo\"]\n[limits]\nfuel = 1000000\n").unwrap();
    let o = oxi(&["run"], &w);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert!(stdout(&o).is_empty(), "{}", text(&o));
    let o = oxi(&["run", "--allow-proc=/bin/echo"], &w);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
}

#[test]
fn argument_injection_is_just_text() {
    let w = world("proc-inject", &proc_src(&["; touch pwned", "$(touch pwned2)", "`touch pwned3`", "&& touch pwned4", "| tee pwned5", "> pwned6", "../../etc/passwd", "--help"], ""));
    let o = oxi(&["run", "main.oxs", "--allow-proc=/bin/echo"], &w);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert!(stdout(&o).contains("out=[; touch pwned $(touch pwned2) `touch pwned3` && touch pwned4 | tee pwned5 > pwned6 ../../etc/passwd --help\\x0a]"), "{}", text(&o));
    for n in ["pwned", "pwned2", "pwned3", "pwned4", "pwned5", "pwned6"] {
        assert!(!w.join(n).exists(), "{n} was created");
    }
    // a NUL cannot be smuggled in either (the argument is refused with status 16)
    let w = world("proc-nul", &proc_src(&["NULARG"], "").replace("\"NULARG\"", "\"a\\u{0}b\""));
    let o = oxi(&["run", "main.oxs", "--allow-proc=/bin/echo"], &w);
    assert!(text(&o).contains("failed 16"), "{}", text(&o));
}

#[test]
fn the_program_cannot_pick_an_executable_by_path_or_another_index() {
    // index 1 does not exist; a path is not even expressible (the parameter is an integer)
    let src = proc_src(&[], "").replace("show(log, proc, 0,", "show(log, proc, 1,");
    let w = world("proc-index", &src);
    let o = oxi(&["run", "main.oxs", "--allow-proc=/bin/echo"], &w);
    assert!(text(&o).contains("failed 16"), "{}", text(&o));
    let src = proc_src(&[], "").replace("show(log, proc, 0,", "show(log, proc, -1,");
    let w = world("proc-index2", &src);
    let o = oxi(&["run", "main.oxs", "--allow-proc=/bin/echo"], &w);
    assert!(text(&o).contains("failed 16"), "{}", text(&o));
}

#[test]
fn a_symlinked_program_runs_the_file_it_pointed_to_at_start() {
    let w = world("proc-link", &proc_src(&["via", "link"], ""));
    std::os::unix::fs::symlink("/bin/echo", w.join("tool")).unwrap();
    let link = w.join("tool");
    let o = oxi(&["run", "main.oxs", &format!("--allow-proc={}", link.display())], &w);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert!(stdout(&o).contains("out=[via link\\x0a]"), "{}", text(&o));
    // the notice shows where the link leads (the operator's eyes), the program only sees the typed name
    assert!(text(&o).contains("-> /"), "{}", text(&o));
    // a link to a directory or to nothing is refused at start
    std::os::unix::fs::symlink("/bin", w.join("dirlink")).unwrap();
    std::os::unix::fs::symlink("/nonexistent", w.join("dead")).unwrap();
    for l in ["dirlink", "dead"] {
        let o = oxi(&["run", "main.oxs", &format!("--allow-proc={}", w.join(l).display())], &w);
        assert_eq!(o.status.code(), Some(2), "{l}: {}", text(&o));
    }
}

#[test]
fn the_environment_is_empty_unless_the_operator_names_variables() {
    let w = world("proc-env", &proc_src(&[], ""));
    let mut c = oxi_cmd(&["run", "main.oxs", "--allow-proc=/usr/bin/env"], &w);
    c.env("OXI_SECRET_FOR_TEST", "s3cret").env("OXI_PUBLIC_FOR_TEST", "ok");
    let o = c.output().unwrap();
    assert!(stdout(&o).contains("out=[]"), "{}", text(&o));
    assert!(text(&o).contains("warning:"), "env is a launcher and is warned about: {}", text(&o));
    let mut c = oxi_cmd(&["run", "main.oxs", "--allow-proc=/usr/bin/env", "--proc-env=OXI_PUBLIC_FOR_TEST"], &w);
    c.env("OXI_SECRET_FOR_TEST", "s3cret").env("OXI_PUBLIC_FOR_TEST", "ok");
    let o = c.output().unwrap();
    assert!(stdout(&o).contains("out=[OXI_PUBLIC_FOR_TEST=ok\\x0a]"), "{}", text(&o));
    assert!(!text(&o).contains("s3cret"));
}

#[test]
fn the_time_limit_and_the_output_limit_apply() {
    let w = world("proc-limits", &proc_src(&["30"], ""));
    let t = Instant::now();
    let o = oxi(&["run", "main.oxs", "--allow-proc=/bin/sleep", "--proc-timeout=1"], &w);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert!(stdout(&o).contains("exit=-1 outcome=2"), "{}", text(&o));
    assert!(t.elapsed() < Duration::from_secs(20), "took {:?}", t.elapsed());
    let w = world("proc-out", &proc_src(&["-c", "100000", "/dev/zero"], ""));
    let o = oxi(&["run", "main.oxs", "--allow-proc=/usr/bin/head", "--proc-max-output-kib=1", "--fuel", "100000000"], &w);
    assert!(stdout(&o).contains("exit=0 outcome=0 truncated=1"), "{}", text(&o));
}

#[test]
fn a_program_inside_a_writable_file_grant_is_warned_about() {
    let w = world("proc-overlap", &proc_src(&[], ""));
    std::fs::create_dir_all(w.join("bin")).unwrap();
    std::fs::copy("/bin/true", w.join("bin/tool")).unwrap();
    let tool = w.join("bin/tool");
    let o = oxi(&["run", "main.oxs", &format!("--allow-proc={}", tool.display()), "--allow-fs=bin"], &w);
    assert!(text(&o).contains("lies inside the read-write file grant"), "{}", text(&o));
    let o = oxi(&["run", "main.oxs", &format!("--allow-proc={}", tool.display()), "--allow-fs=bin:ro"], &w);
    assert!(!text(&o).contains("lies inside"), "{}", text(&o));
}

// ----------------------------------------------------------------- host:net

/// Connects to every outgoing grant by index, sends a line, logs the answer; `INDEX` is the one tried.
const NET_PROGRAM: &str = r#"import { Log } from "host:log";
import { Net } from "host:net";
import { fromUtf8 } from "std/string";

function talk(log: Log, net: Net): Result<i32, i32> {
  log.write(2, `grants=${net.connect_count()} listens=${net.listen_count()}`);
  const conn = net.connect(INDEX, 2000)?;
  net.write(conn, "ping".bytes(), 2000)?;
  net.recv(conn, 100, 2000)?;
  const got = net.chunk(conn)?;
  const text = fromUtf8(got);
  switch (text.kind) {
    case "ok":
      log.write(2, `got ${text.value}`);
    case "err":
      log.write(4, "not utf8");
  }
  net.close(conn)?;
  return Ok(0);
}

export function main(log: Log, net: Net): void {
  const r = talk(log, net);
  switch (r.kind) {
    case "ok":
      log.write(2, "done");
    case "err":
      log.write(4, `failed ${r.error}`);
  }
}
"#;

fn net_src(index: i32) -> String {
    NET_PROGRAM.replace("INDEX", &index.to_string())
}

/// A TCP server that answers every connection with "pong:" plus what it received; counts them.
fn pong_server() -> (u16, std::sync::Arc<AtomicU32>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let n = std::sync::Arc::new(AtomicU32::new(0));
    let n2 = std::sync::Arc::clone(&n);
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            n2.fetch_add(1, Ordering::SeqCst);
            std::thread::spawn(move || {
                let mut s = s;
                let mut b = [0u8; 64];
                if let Ok(k) = s.read(&mut b) {
                    let _ = s.write_all(format!("pong:{}", String::from_utf8_lossy(&b[..k])).as_bytes());
                }
            });
        }
    });
    (port, n)
}

#[test]
fn a_program_connects_only_to_a_granted_address() {
    let (port, hits) = pong_server();
    let (other_port, other_hits) = pong_server();
    let w = world("net-ok", &net_src(0));
    let o = oxi(&["run", "main.oxs", &format!("--allow-net=127.0.0.1:{port}")], &w);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(stdout(&o), "grants=1 listens=0\ngot pong:ping\ndone\n", "{}", text(&o));
    assert!(text(&o).contains(&format!("host:net granted: connect 127.0.0.1:{port}")), "{}", text(&o));
    // escape attempts: another index, a negative one; the other server is never contacted
    for idx in [1, -1, 2] {
        let w = world("net-idx", &net_src(idx));
        let o = oxi(&["run", "main.oxs", &format!("--allow-net=127.0.0.1:{port}")], &w);
        assert!(text(&o).contains("failed 16"), "index {idx}: {}", text(&o));
    }
    // a granted port that nothing listens on: refused (17), not rerouted
    let dead = free_port();
    let w = world("net-dead", &net_src(0));
    let o = oxi(&["run", "main.oxs", &format!("--allow-net=127.0.0.1:{dead}")], &w);
    assert!(text(&o).contains("failed 17"), "{}", text(&o));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    assert_eq!(other_hits.load(Ordering::SeqCst), 0, "port {other_port} was contacted");
}

#[test]
fn a_granted_name_is_resolved_at_start() {
    // `localhost` is in every hosts file: no network lookup is involved
    let (port, _) = pong_server();
    let w = world("net-name", &net_src(0));
    let o = oxi(&["run", "main.oxs", &format!("--allow-net=localhost:{port}")], &w);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert!(stdout(&o).contains("got pong:ping"), "{}", text(&o));
    // the notice shows what the name was pinned to
    assert!(text(&o).contains(&format!("connect localhost:{port} -> ")), "{}", text(&o));
}

#[test]
fn without_a_grant_the_program_does_not_run_and_bad_net_grants_are_operator_errors() {
    let w = world("net-ungranted", &net_src(0));
    let o = oxi(&["run", "main.oxs"], &w);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    let t = text(&o);
    assert!(t.contains("OXS-E0400") && t.contains("host:net@1") && t.contains("--allow-net"), "{t}");
    assert!(stdout(&o).is_empty(), "{t}");
    let o = oxi(&["run", "main.oxs", "--allow-proc=/bin/true", "--allow-fs=."], &w);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    for bad in ["--allow-net=", "--allow-net=host", "--allow-net=127.0.0.1:0", "--allow-net=127.0.0.1:70000", "--allow-net=a b:80", "--allow-net=http://x:80", "--allow-listen=localhost:80", "--allow-listen=127.0.0.1", "--allow-listen=127.0.0.1:0"] {
        let o = oxi(&["run", "main.oxs", bad], &w);
        assert_eq!(o.status.code(), Some(2), "{bad}: {}", text(&o));
        assert!(stdout(&o).is_empty(), "{bad}: {}", text(&o));
    }
    // only listening was granted: connecting by index 0 is refused by the host
    let o = oxi(&["run", "main.oxs", &format!("--allow-listen=127.0.0.1:{}", free_port())], &w);
    assert!(stdout(&o).contains("grants=0 listens=1") && text(&o).contains("failed 16"), "{}", text(&o));
    let o = oxi(&["run", "main.oxs", "--allow-listen=0.0.0.0:45999"], &w);
    assert!(text(&o).contains("warning: --allow-listen=0.0.0.0:45999"), "{}", text(&o));
}

// ------------------------------------------------------ the counter App Server

struct Server {
    child: Child,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn http(port: u16, request: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s.write_all(request.as_bytes()).unwrap();
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    String::from_utf8_lossy(&out).into_owned()
}

fn post(port: u16, token: Option<&str>, body: &str) -> String {
    let auth = token.map_or(String::new(), |t| format!("Authorization: Bearer {t}\r\n"));
    http(port, &format!("POST /events HTTP/1.1\r\nHost: x\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()))
}

fn event(action: &str, session: i64) -> String {
    format!("{{\"action\":\"{action}\",\"state\":{{\"counter\":\"0\"}},\"session_id\":{session},\"username\":null}}")
}

#[test]
fn the_counter_app_server_written_in_oxiscript_serves_oxiterm_events() {
    let w = tmp("counter");
    std::fs::create_dir_all(w.join("secrets")).unwrap();
    std::fs::write(w.join("secrets/app-token"), "correct-horse-battery\n").unwrap();
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/oxs-counter-server.oxs");
    std::fs::copy(&example, w.join("main.oxs")).unwrap();
    let port = free_port();
    let child = oxi_cmd(&["run", "main.oxs", "--fuel", "2000000000", &format!("--allow-listen=127.0.0.1:{port}"), "--allow-fs=secrets=secrets:ro"], &w).spawn().unwrap();
    let mut server = Server { child };
    // wait until it listens (the program compiles first)
    let t = Instant::now();
    loop {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(60), "the server did not start");
        assert!(server.child.try_wait().unwrap().is_none(), "the server stopped early");
        std::thread::sleep(Duration::from_millis(100));
    }
    // (that probe connection sent nothing and closed: the server answers 400 into the void and goes on)
    let tok = "correct-horse-battery";
    let wrong = ["", "nope", "correct-horse-batter", "correct-horse-batteryX", "Bearer correct-horse-battery"];
    for t in wrong {
        let r = post(port, Some(t), &event("counter_inc", 1));
        assert!(r.starts_with("HTTP/1.1 401"), "token `{t}`: {r}");
    }
    assert!(post(port, None, &event("counter_inc", 1)).starts_with("HTTP/1.1 401"));
    // the same request with the token
    let r = post(port, Some(tok), &event("counter_inc", 1));
    assert!(r.starts_with("HTTP/1.1 200 OK") && r.ends_with("{\"counter\": 1}"), "{r}");
    assert!(post(port, Some(tok), &event("counter_inc", 1)).ends_with("{\"counter\": 2}"));
    assert!(post(port, Some(tok), &event("counter_inc", 2)).ends_with("{\"counter\": 1}"), "sessions are separate");
    assert!(post(port, Some(tok), &event("counter_dec", 1)).ends_with("{\"counter\": 1}"));
    assert!(post(port, Some(tok), &event("counter_dec", 2)).ends_with("{\"counter\": 0}"));
    assert!(post(port, Some(tok), &event("counter_reset", 1)).ends_with("{\"counter\": 0}"));
    assert!(post(port, Some(tok), &event("counter_dec", 1)).ends_with("{\"counter\": -1}"));
    // unknown actions are not errors
    let r = post(port, Some(tok), &event("set:tab=player", 1));
    assert!(r.starts_with("HTTP/1.1 204"), "{r}");
    // malformed input
    assert!(post(port, Some(tok), "{not json").starts_with("HTTP/1.1 400"));
    assert!(post(port, Some(tok), "{\"action\":5,\"session_id\":1}").starts_with("HTTP/1.1 400"));
    assert!(post(port, Some(tok), "{\"action\":\"counter_inc\"}").starts_with("HTTP/1.1 400"));
    assert!(http(port, "GET /events HTTP/1.1\r\nHost: x\r\n\r\n").starts_with("HTTP/1.1 405"));
    assert!(http(port, "GET /secrets HTTP/1.1\r\nHost: x\r\n\r\n").starts_with("HTTP/1.1 404"));
    assert!(http(port, "garbage\r\n\r\n").starts_with("HTTP/1.1 400"));
    assert!(http(port, "POST /events HTTP/1.1\r\nContent-Length: 99999999\r\n\r\n").starts_with("HTTP/1.1 413"));
    // a client that sends half a request and goes quiet delays the others by at most the read timeout
    let slow = TcpStream::connect(("127.0.0.1", port)).unwrap();
    {
        let mut s = &slow;
        s.write_all(b"POST /events HTT").unwrap();
    }
    let t = Instant::now();
    let r = post(port, Some(tok), &event("counter_inc", 3));
    assert!(r.ends_with("{\"counter\": 1}"), "{r}");
    assert!(t.elapsed() < Duration::from_secs(15), "{:?}", t.elapsed());
    drop(slow);
    // stop it; it reports and exits cleanly
    let r = post(port, Some(tok), &event("counter_shutdown", 1));
    assert!(r.ends_with("{\"counter\": -1}"), "{r}");
    let t = Instant::now();
    let status = loop {
        if let Some(s) = server.child.try_wait().unwrap() {
            break s;
        }
        assert!(t.elapsed() < Duration::from_secs(30), "the server did not stop");
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut out = String::new();
    server.child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    let mut err = String::new();
    server.child.stderr.take().unwrap().read_to_string(&mut err).unwrap();
    assert!(status.success(), "{out}{err}");
    assert!(out.contains("listening on 127.0.0.1:") && out.contains("session 1: counter_inc -> 1") && out.contains("stopped; 3 session(s) served"), "{out}{err}");
    assert!(!out.contains("correct-horse"), "the token was logged");
}

#[test]
fn the_counter_server_refuses_to_serve_with_a_weak_or_missing_token() {
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/oxs-counter-server.oxs");
    for (tag, token) in [("short", Some("abc")), ("missing", None)] {
        let w = tmp(&format!("counter-{tag}"));
        std::fs::create_dir_all(w.join("secrets")).unwrap();
        if let Some(t) = token {
            std::fs::write(w.join("secrets/app-token"), t).unwrap();
        }
        std::fs::copy(&example, w.join("main.oxs")).unwrap();
        let o = oxi(&["run", "main.oxs", "--fuel", "2000000000", &format!("--allow-listen=127.0.0.1:{}", free_port()), "--allow-fs=secrets=secrets:ro"], &w);
        assert!(text(&o).contains("failed with status") || text(&o).contains("refusing to serve"), "{tag}: {}", text(&o));
        assert!(!stdout(&o).contains("listening"), "{tag}: {}", text(&o));
    }
}
