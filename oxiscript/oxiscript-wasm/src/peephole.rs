//! Local-variable peephole for generated function bodies (stage 8.Perf, slice 1).
//!
//! The code generator gives every OxiIR value its own Wasm local and emits
//! `local.get a; local.get b; op; local.set c` for each instruction. wasmi charges one
//! unit of fuel per Wasm operator (`docs/research/oxiscript-memory-performance-verification.md`
//! A1), so most of the fuel of a loop goes to `local.get`/`local.set` traffic. This pass works
//! on the *bytes* of one finished body and only touches `local.get`/`set`/`tee` and constants:
//!
//! * A: `const c; local.set x` where `x` is written only there: every `local.get x` becomes
//!   the constant, the pair disappears.
//! * D: `local.get a; local.set b` where `b` is written only there and `a` is a parameter
//!   nobody writes or a local written once: reads of `b` read `a` (SSA values are immutable,
//!   and a use of `b` is dominated by its single definition, so `a` still has that value).
//! * B: `local.set x; local.get x` with `x` read only there: the value stays on the stack.
//! * C: `local.set x; local.get x` with other readers: `local.tee x`.
//! * a `local.set` whose local is never read becomes `drop` (no fuel), a never-read
//!   `local.tee` disappears.
//!
//! Nothing here changes which operations run, only how values travel between them, so traps,
//! host calls and their order are untouched. A body that cannot be decoded is left as it was.

use wasmparser::{BinaryReader, Operator, OperatorsReader};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum K {
    Get(u32),
    Set(u32),
    Tee(u32),
    Const,
    Drop,
    Other,
}

#[derive(Clone, Copy, Debug)]
struct I {
    s: usize,
    e: usize,
    k: K,
}

/// Replacement source for a live instruction.
#[derive(Clone, Copy, Debug)]
enum Emit {
    /// the bytes `s..e` of the original body
    Orig(usize, usize),
    /// `local.get n`
    Get(u32),
    /// `local.tee n`
    Tee(u32),
    /// `drop`
    Drop,
}

#[derive(Clone, Copy, Debug)]
struct Item {
    k: K,
    emit: Emit,
}

fn decode(code: &[u8]) -> Option<Vec<I>> {
    let mut r = OperatorsReader::new(BinaryReader::new(code, 0));
    let mut out = Vec::new();
    while !r.eof() {
        let s = r.original_position();
        let op = r.read().ok()?;
        let e = r.original_position();
        let k = match op {
            Operator::LocalGet { local_index } => K::Get(local_index),
            Operator::LocalSet { local_index } => K::Set(local_index),
            Operator::LocalTee { local_index } => K::Tee(local_index),
            Operator::I32Const { .. } | Operator::I64Const { .. } | Operator::F32Const { .. } | Operator::F64Const { .. } => K::Const,
            Operator::Drop => K::Drop,
            _ => K::Other,
        };
        out.push(I { s: s as usize, e: e as usize, k });
    }
    Some(out)
}

fn encode_local(op: u8, n: u32, out: &mut Vec<u8>) {
    out.push(op);
    let mut v = n;
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            break;
        }
        out.push(b | 0x80);
    }
}

fn write_out(code: &[u8], items: &[Item]) -> Vec<u8> {
    let mut out = Vec::with_capacity(code.len());
    for it in items {
        match it.emit {
            Emit::Orig(s, e) => out.extend_from_slice(&code[s..e]),
            Emit::Get(n) => encode_local(0x20, n, &mut out),
            Emit::Tee(n) => encode_local(0x22, n, &mut out),
            Emit::Drop => out.push(0x1A),
        }
    }
    out
}

/// Optimise the instruction bytes of one function body (without the trailing `end`).
/// `nparams` = number of parameters (locals below it are parameters).
pub(crate) fn optimize(code: &[u8], nparams: u32) -> Vec<u8> {
    let Some(ins) = decode(code) else { return code.to_vec() };
    let mut items: Vec<Item> = ins
        .iter()
        .map(|i| Item {
            k: i.k,
            emit: Emit::Orig(i.s, i.e),
        })
        .collect();
    for _ in 0..4 {
        let before = items.len();
        let changed = round(code, &mut items, nparams);
        if !changed && items.len() == before {
            break;
        }
    }
    write_out(code, &items)
}

fn counts(items: &[Item]) -> (std::collections::HashMap<u32, u32>, std::collections::HashMap<u32, u32>) {
    let mut reads = std::collections::HashMap::new();
    let mut writes = std::collections::HashMap::new();
    for it in items {
        match it.k {
            K::Get(x) => *reads.entry(x).or_insert(0) += 1,
            K::Set(x) | K::Tee(x) => *writes.entry(x).or_insert(0) += 1,
            _ => {}
        }
    }
    (reads, writes)
}

fn round(code: &[u8], items: &mut Vec<Item>, nparams: u32) -> bool {
    let mut changed = false;
    let (reads, writes) = counts(items);
    let w = |x: u32| writes.get(&x).copied().unwrap_or(0);
    let r = |x: u32| reads.get(&x).copied().unwrap_or(0);

    // A: constants; D: copies
    let mut const_of: std::collections::HashMap<u32, (usize, usize)> = std::collections::HashMap::new();
    let mut alias_of: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
    let mut dead = vec![false; items.len()];
    for i in 0..items.len().saturating_sub(1) {
        if dead[i] || dead[i + 1] {
            continue;
        }
        match (items[i].k, items[i + 1].k) {
            (K::Const, K::Set(x)) if x >= nparams && w(x) == 1 => {
                if let Emit::Orig(s, e) = items[i].emit {
                    const_of.insert(x, (s, e));
                    dead[i] = true;
                    dead[i + 1] = true;
                }
            }
            (K::Get(a), K::Set(b)) if b >= nparams && b != a && w(b) == 1 && ((a < nparams && w(a) == 0) || (a >= nparams && w(a) == 1)) => {
                alias_of.insert(b, a);
                dead[i] = true;
                dead[i + 1] = true;
            }
            _ => {}
        }
    }
    // a copy of a copy: resolve chains, and a copy of a constant becomes that constant
    let resolve = |mut x: u32| {
        let mut n = 0;
        while let Some(a) = alias_of.get(&x) {
            x = *a;
            n += 1;
            if n > 64 {
                break;
            }
        }
        x
    };
    if !const_of.is_empty() || !alias_of.is_empty() {
        // an alias target that was itself turned into a constant must not be read as a local
        let mut out = Vec::with_capacity(items.len());
        for (idx, it) in items.iter().enumerate() {
            if dead[idx] {
                continue;
            }
            let mut it = *it;
            if let K::Get(x) = it.k {
                let t = resolve(x);
                if let Some((s, e)) = const_of.get(&t) {
                    it = Item { k: K::Const, emit: Emit::Orig(*s, *e) };
                } else if t != x {
                    it = Item { k: K::Get(t), emit: Emit::Get(t) };
                }
            }
            out.push(it);
        }
        *items = out;
        changed = true;
        return changed;
    }

    // B / C: set x; get x
    let (reads, writes) = counts(items);
    let _ = writes;
    let r2 = |x: u32| reads.get(&x).copied().unwrap_or(0);
    let _ = r;
    let mut out: Vec<Item> = Vec::with_capacity(items.len());
    let mut i = 0;
    while i < items.len() {
        let it = items[i];
        // a value that is pushed only to be dropped
        if matches!(it.k, K::Get(_) | K::Const) && i + 1 < items.len() && items[i + 1].k == K::Drop {
            i += 2;
            changed = true;
            continue;
        }
        if let K::Set(x) = it.k {
            if i + 1 < items.len() {
                if let K::Get(y) = items[i + 1].k {
                    if x == y {
                        if r2(x) == 1 {
                            i += 2;
                            changed = true;
                            continue;
                        }
                        out.push(Item { k: K::Tee(x), emit: Emit::Tee(x) });
                        i += 2;
                        changed = true;
                        continue;
                    }
                }
            }
            if r2(x) == 0 && x >= nparams {
                out.push(Item { k: K::Drop, emit: Emit::Drop });
                i += 1;
                changed = true;
                continue;
            }
        }
        if let K::Tee(x) = it.k {
            if r2(x) == 0 && x >= nparams {
                i += 1;
                changed = true;
                continue;
            }
        }
        out.push(it);
        i += 1;
    }
    *items = out;
    let _ = code;
    changed
}
