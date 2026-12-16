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

/// What the peephole did to one function body (stage 8.IR2 slice S2, the instrument behind the gate "zero rewrites on
/// locals that belong to IR values"). A local is an *IR-value local* when its index is below `ir_end` (parameters and
/// the locals the code generator declares for IR values); above are the code generator's own temporaries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stats {
    /// rounds that ran (a round that changed nothing ends the loop and is counted)
    pub rounds: u32,
    /// the fourth round still changed something (the round cap was binding)
    pub cap_hit: bool,
    /// rewrites on IR-value locals / on temporaries: rule A, D (the copy and the constant), B, C, dead set, dead tee,
    /// push-then-drop
    pub ir: u32,
    pub tmp: u32,
    /// rule D between an IR-value local and a temporary
    pub cross_d: u32,
    /// rule B or C on a local that is written more than once (a block parameter of a merge: a per-value placement
    /// cannot say which of its writes stays on the stack)
    pub bc_multi: u32,
    /// per round: bit 0 A/D on an IR local, 1 A/D on a temp, 2 B/C/dead on an IR local, 3 B/C/dead on a temp
    pub round_flags: Vec<u8>,
}

impl Stats {
    /// The temp A/D of an earlier round delayed an IR-value B/C (the coupling the S2 design has to know about).
    #[allow(dead_code)]
    pub(crate) fn coupled(&self) -> bool {
        for (i, f) in self.round_flags.iter().enumerate() {
            if f & 0b11 == 0b10 && self.round_flags[i + 1..].iter().any(|g| g & 0b100 != 0) {
                return true;
            }
        }
        false
    }
}

/// Optimise the instruction bytes of one function body (without the trailing `end`) and report what was done.
/// `nparams` = number of parameters (locals below it are parameters); `ir_end` is the first local index that is a code-generator temporary.
pub(crate) fn optimize_stats(code: &[u8], nparams: u32, ir_end: u32) -> (Vec<u8>, Stats) {
    let mut st = Stats::default();
    let Some(ins) = decode(code) else { return (code.to_vec(), st) };
    let mut items: Vec<Item> = ins
        .iter()
        .map(|i| Item {
            k: i.k,
            emit: Emit::Orig(i.s, i.e),
        })
        .collect();
    for k in 0..4 {
        let before = items.len();
        st.rounds += 1;
        let mut flags = 0u8;
        let changed = round(code, &mut items, nparams, ir_end, &mut st, &mut flags);
        st.round_flags.push(flags);
        if !changed && items.len() == before {
            break;
        }
        if k == 3 {
            st.cap_hit = true;
        }
    }
    (write_out(code, &items), st)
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

fn round(code: &[u8], items: &mut Vec<Item>, nparams: u32, ir_end: u32, st: &mut Stats, flags: &mut u8) -> bool {
    // `note(x, bit)`: one rewrite on local `x`; `bit` is the flag bit of an IR local (the temp bit is the next one up)
    let mut note = |st: &mut Stats, x: u32, bit: u8| {
        if x < ir_end {
            st.ir += 1;
            *flags |= 1 << bit;
        } else {
            st.tmp += 1;
            *flags |= 1 << (bit + 1);
        }
    };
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
                    note(st, x, 0);
                    dead[i] = true;
                    dead[i + 1] = true;
                }
            }
            (K::Get(a), K::Set(b)) if b >= nparams && b != a && w(b) == 1 && ((a < nparams && w(a) == 0) || (a >= nparams && w(a) == 1)) => {
                alias_of.insert(b, a);
                note(st, b, 0);
                if (a < ir_end) != (b < ir_end) {
                    st.cross_d += 1;
                }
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
    let w2 = |x: u32| writes.get(&x).copied().unwrap_or(0);
    let r2 = |x: u32| reads.get(&x).copied().unwrap_or(0);
    let _ = r;
    let mut out: Vec<Item> = Vec::with_capacity(items.len());
    let mut i = 0;
    while i < items.len() {
        let it = items[i];
        // a value that is pushed only to be dropped
        if matches!(it.k, K::Get(_) | K::Const) && i + 1 < items.len() && items[i + 1].k == K::Drop {
            if let K::Get(x) = it.k {
                note(st, x, 2);
            }
            i += 2;
            changed = true;
            continue;
        }
        if let K::Set(x) = it.k {
            if i + 1 < items.len() {
                if let K::Get(y) = items[i + 1].k {
                    if x == y {
                        note(st, x, 2);
                        if w2(x) > 1 {
                            st.bc_multi += 1;
                        }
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
                note(st, x, 2);
                out.push(Item { k: K::Drop, emit: Emit::Drop });
                i += 1;
                changed = true;
                continue;
            }
        }
        if let K::Tee(x) = it.k {
            if r2(x) == 0 && x >= nparams {
                note(st, x, 2);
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
