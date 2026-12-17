#![allow(dead_code, clippy::pedantic, clippy::nursery)]
//! The seeded generator of async OxiScript programs of stage 8.IR2 S6 (`ir2_gen_async`, spec 10.3 item 2), shared by the
//! port differential of `oxiscript-lower` and the native w2c2 test of `oxiscript-native`: `program(seed)` is the source.
//! Only `std`; every program imports `host:log` and logs through it.

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn chance(&mut self, pct: u64) -> bool {
        self.below(100) < pct
    }
}

const PRELUDE: &str = r#"import { Log } from "host:log";
async function nop(): void {
}
async function pause(): void {
  await scope(async (s: Scope): void => {
    const t = s.spawn(nop());
    await t;
  });
}
async function depth(n: i32): i32 {
  if (n === 0) {
    await pause();
    return 0;
  }
  return (await depth(n - 1)) + 1;
}
async function forever(log: Log, name: string): i32 {
  defer {
    log.write(2, `${name} stopped`);
  }
  for (const i of range(0, 1000)) {
    await pause();
  }
  return 1;
}
async function foreverr(log: Log, name: string): Result<i32, string> {
  defer {
    log.write(2, `${name} stopped`);
  }
  for (const i of range(0, 1000)) {
    await pause();
  }
  return Ok(1);
}
struct P {
  x: i32;
  y: i32;
}
class C {
  v: i32;
  constructor(v: i32) {
    this.v = v;
  }
}
"#;

/// One generated statement of function `i` (callees are the functions below it, so the call graph is acyclic).
fn stmt(r: &mut Rng, i: usize, id: &mut u32, depth: u32, out: &mut String, results: &[bool]) {
    let ind = "  ".repeat(depth as usize + 1);
    *id += 1;
    let k = *id;
    let callee = |r: &mut Rng| -> Option<usize> { if i == 0 { None } else { Some(r.below(i as u64) as usize) } };
    match r.below(22) {
        0 | 1 => {
            if let Some(j) = callee(r) {
                if results[j] {
                    out.push_str(&format!("{ind}{{ const r{k} = await f{j}(log, acc % 7); switch (r{k}.kind) {{ case \"ok\": acc = (acc + r{k}.value) % 1000; case \"err\": acc = acc + 1; }} }}\n"));
                } else {
                    out.push_str(&format!("{ind}acc = (acc + (await f{j}(log, acc % 7))) % 1000;\n"));
                }
            } else {
                out.push_str(&format!("{ind}await pause();\n"));
            }
        }
        2 => out.push_str(&format!("{ind}await pause();\n")),
        3 => out.push_str(&format!("{ind}p.x = p.x + acc;\n{ind}arr.push(p.x);\n")),
        4 => out.push_str(&format!("{ind}s = `${{s}}${{acc}}`;\n")),
        5 => {
            // a value defined before an await and used after it
            out.push_str(&format!("{ind}{{ const keep{k} = `k{k}`; const nums{k}: i32[] = [acc, 2, 3]; await pause(); acc = (acc + nums{k}.length + keep{k}.byteLength) % 1000; }}\n"));
        }
        6 => {
            let n = 2 + r.below(3);
            out.push_str(&format!("{ind}for (const i{k} of range(0, {n})) {{\n"));
            out.push_str(&format!("{ind}  acc = (acc + i{k}) % 1000;\n"));
            if depth < 2 {
                stmt(r, i, id, depth + 1, out, results);
            }
            out.push_str(&format!("{ind}  await pause();\n{ind}}}\n"));
        }
        7 => {
            out.push_str(&format!("{ind}if (acc % 2 === 0) {{\n"));
            stmt(r, i, id, depth + 1, out, results);
            out.push_str(&format!("{ind}}} else {{\n{ind}  await pause();\n"));
            if depth < 2 {
                stmt(r, i, id, depth + 1, out, results);
            }
            out.push_str(&format!("{ind}}}\n"));
        }
        8 => {
            out.push_str(&format!("{ind}{{\n{ind}  defer {{\n{ind}    log.write(2, `defer{k} ${{acc}}`);\n{ind}  }}\n"));
            if depth < 2 {
                stmt(r, i, id, depth + 1, out, results);
            }
            out.push_str(&format!("{ind}  await pause();\n{ind}}}\n"));
        }
        9 => {
            if let Some(j) = callee(r) {
                if !results[j] {
                    out.push_str(&format!(
                        "{ind}acc = (acc + (await scope(async (sc{k}: Scope): i32 => {{ const t{k} = sc{k}.spawn(f{j}(log, 1)); await pause(); return await t{k}; }}))) % 1000;\n"
                    ));
                    return;
                }
            }
            out.push_str(&format!("{ind}await pause();\n"));
        }
        10 => {
            if let Some(j) = callee(r) {
                if !results[j] {
                    out.push_str(&format!(
                        "{ind}await scope(async (sc{k}: Scope): void => {{\n{ind}  const a{k} = sc{k}.spawn(forever(log, \"w{k}\"));\n{ind}  await pause();\n{ind}  select {{\n{ind}    case v = await f{j}(log, 1):\n{ind}      log.write(2, `sel{k} ${{v}}`);\n{ind}    case w = await a{k}:\n{ind}      log.write(2, `slow{k} ${{w}}`);\n{ind}  }}\n{ind}}});\n"
                    ));
                    return;
                }
            }
            out.push_str(&format!("{ind}await pause();\n"));
        }
        11 => {
            // cancellation by `t.cancel()` and, for the sibling, by leaving the scope through `?`
            out.push_str(&format!(
                "{ind}{{ const rs{k} = await scope(async (sc{k}: Scope): Result<i32, string> => {{ const a{k} = sc{k}.spawn(forever(log, \"c{k}\")); const b{k} = sc{k}.spawn(forever(log, \"e{k}\")); await pause(); a{k}.cancel(); const bad{k}: Result<i32, string> = Err(\"early{k}\"); const v{k} = bad{k}?; return Ok(v{k} + (await b{k})); }}); switch (rs{k}.kind) {{ case \"ok\": acc = acc + 1; case \"err\": log.write(2, rs{k}.error); }} }}\n"
            ));
        }
        12 => {
            out.push_str(&format!("{ind}{{ const g{k} = (x: i32): i32 => x + n + acc; await pause(); acc = (acc + g{k}(1)) % 1000; }}\n"));
        }
        13 => {
            out.push_str(&format!("{ind}{{ const c{k} = new C(acc); await pause(); c{k}.v = c{k}.v + 1; acc = (acc + c{k}.v) % 1000; }}\n"));
        }
        14 => {
            out.push_str(&format!("{ind}{{ let u{k}: string; u{k} = `u${{acc}}`; await pause(); log.write(2, u{k}); }}\n"));
        }
        15 => {
            out.push_str(&format!("{ind}{{ let q{k}: P = {{ x: acc, y: 2 }}; await pause(); const r{k} = q{k}; q{k}.x = q{k}.x + 1; await pause(); acc = (acc + q{k}.x + r{k}.x) % 1000; }}\n"));
        }
        16 => {
            out.push_str(&format!("{ind}acc = (acc + (await depth({}))) % 1000;\n", 66 + r.below(8)));
        }
        17 => {
            out.push_str(&format!("{ind}{{ const arr{k}: string[] = [s, `a${{acc}}`]; await pause(); arr{k}.push(`b`); acc = (acc + arr{k}.length) % 1000; }}\n"));
        }
        18 => {
            // an `await` in a loop with a loop-carried string and a break
            out.push_str(&format!("{ind}{{ let t{k} = \"\"; for (const j{k} of range(0, 4)) {{ t{k} = `${{t{k}}}${{j{k}}}`; await pause(); if (acc > 900) {{ break; }} }} s = `${{s}}${{t{k}}}`; }}\n"));
        }
        19 => {
            out.push_str(&format!(
                "{ind}{{ const rr{k} = await tryScope(async (ts{k}: TryScope<string>): Result<i32, string> => {{ const tt{k} = ts{k}.spawn(bad{k}()); const slow{k} = ts{k}.spawn(foreverr(log, \"t{k}\")); await pause(); const y = await tt{k}?; const z = await slow{k}?; return Ok(y + z); }}); switch (rr{k}.kind) {{ case \"ok\": acc = acc + 1; case \"err\": log.write(2, rr{k}.error); }} }}\n"
            ));
        }
        20 => out.push_str(&format!("{ind}log.write(2, `step{k} ${{acc}} ${{s}} ${{p.x}} ${{arr.length}}`);\n")),
        _ => {
            out.push_str(&format!("{ind}acc = acc + 1;\n"));
        }
    }
}

/// The source of generated program `seed`.
pub fn program(seed: u64) -> String {
    let mut r = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    for _ in 0..4 {
        r.next();
    }
    let nf = 3 + r.below(4) as usize;
    let mut src = String::from(PRELUDE);
    let mut results = vec![false; nf];
    let mut id = 0u32;
    // `bad<k>` helpers of the tryScope statements are declared once per statement id: collect them
    let mut bads: Vec<u32> = Vec::new();
    for i in 0..nf {
        let res = r.chance(25);
        results[i] = res;
        let mut body = String::new();
        let n_stmts = 3 + r.below(6);
        for _ in 0..n_stmts {
            let before = id;
            stmt(&mut r, i, &mut id, 0, &mut body, &results[..i.max(1).min(nf)]);
            for k in before + 1..=id {
                if body.contains(&format!("bad{k}()")) {
                    bads.push(k);
                }
            }
        }
        let head = if res { format!("async function f{i}(log: Log, n: i32): Result<i32, string> {{\n") } else { format!("async function f{i}(log: Log, n: i32): i32 {{\n") };
        src.push_str(&head);
        src.push_str("  let acc: i32 = n;\n  let s: string = \"s\";\n  let p: P = { x: 1, y: 2 };\n  const arr: i32[] = [1];\n");
        if r.chance(30) {
            src.push_str(&format!("  defer {{\n    log.write(2, `f{i} done ${{acc}}`);\n  }}\n"));
        }
        src.push_str(&body);
        if res {
            src.push_str(&format!("  if (acc % 5 === 0) {{\n    return Err(`f{i} failed`);\n  }}\n  return Ok(acc + p.x + arr.length);\n}}\n"));
        } else {
            src.push_str("  return acc + p.x + arr.length;\n}\n");
        }
    }
    bads.sort_unstable();
    bads.dedup();
    for k in bads {
        src.push_str(&format!("async function bad{k}(): Result<i32, string> {{\n  return Err(\"boom{k}\");\n}}\n"));
    }
    src.push_str(&format!(
        "export async function main(log: Log): void {{\n  const r = await f{}(log, {});\n",
        nf - 1,
        r.below(20)
    ));
    if results[nf - 1] {
        src.push_str("  switch (r.kind) {\n    case \"ok\":\n      log.write(2, `r ${r.value}`);\n    case \"err\":\n      log.write(4, r.error);\n  }\n}\n");
    } else {
        src.push_str("  log.write(2, `r ${r}`);\n}\n");
    }
    src
}

