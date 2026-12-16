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
    /// a `drop` that replaced the `local.set` of a local nobody reads
    dead_drop: Option<u32>,
}

/// What the peephole decided about one IR-value local; the input of [`crate::place`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dec {
    /// rule A: `const; set x`, the reads become the constant
    Remat,
    /// rule D: `get a; set x`, the reads read `a`
    Alias(u32),
    /// rule B: `set x; get x` with no other reader
    Stack,
    /// rule C: `set x; get x` with other readers
    Tee,
    /// a `set` of a local nobody reads
    Drop,
    /// the same, but v1 ended with the `drop` still behind the push that fed it (the round cap stopped the peephole
    /// before it took the pair away): the `drop` stays
    DropKeep,
}

/// The decisions of one body (only locals below `ir_end` are recorded).
#[derive(Debug, Default)]
pub(crate) struct Decisions {
    pub dec: std::collections::HashMap<u32, Dec>,
    hits: std::collections::HashMap<u32, u32>,
    ir_end: u32,
    /// two rules decided differently about one local
    conflict: bool,
}

impl Decisions {
    /// Record a decision about local `x`. `any_class`: also for a code-generator temporary (the single-write rules A
    /// and D, which hold for the local as a whole); the others only for locals of IR values.
    fn hit(&mut self, x: u32, d: Dec, any_class: bool) {
        if x >= self.ir_end && !any_class {
            return;
        }
        if self.dec.insert(x, d).is_some_and(|old| old != d) {
            self.conflict = true;
        }
        *self.hits.entry(x).or_insert(0) += 1;
    }
}

/// `frozen`: locals below it are left alone (every event on them is opaque to the rules).
fn decode(code: &[u8], frozen: u32) -> Option<Vec<I>> {
    let mut r = OperatorsReader::new(BinaryReader::new(code, 0));
    let mut out = Vec::new();
    while !r.eof() {
        let s = r.original_position();
        let op = r.read().ok()?;
        let e = r.original_position();
        let k = match op {
            Operator::LocalGet { local_index } if local_index >= frozen => K::Get(local_index),
            Operator::LocalSet { local_index } if local_index >= frozen => K::Set(local_index),
            Operator::LocalTee { local_index } if local_index >= frozen => K::Tee(local_index),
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
    /// why the decisions do not describe the whole rewrite (empty: they do)
    pub declined: &'static str,
}

impl Stats {
    /// The temp A/D of an earlier round delayed an IR-value B/C (the coupling the S2 design has to know about).
    #[cfg(feature = "ir2-diff")]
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
#[cfg(feature = "ir2-diff")]
pub(crate) fn optimize_stats(code: &[u8], nparams: u32, ir_end: u32) -> (Vec<u8>, Stats) {
    let (out, st, _) = run(code, nparams, ir_end, 0);
    (out, st)
}

/// `optimize_stats` on a body whose locals below `ir_end` were already placed: only the code generator's own
/// temporaries are rewritten.
pub(crate) fn optimize_temporaries(code: &[u8], nparams: u32, ir_end: u32) -> (Vec<u8>, Stats) {
    let (out, st, _) = run(code, nparams, ir_end, ir_end);
    (out, st)
}

/// Optimise the body and report what the peephole decided about the IR-value locals, when every decision holds for
/// the local as a whole (all its writes) and the rewrite can be reproduced by emitting the body with those decisions
/// in the first place (`None`: the body has a shape the decisions cannot describe).
pub(crate) fn run(code: &[u8], nparams: u32, ir_end: u32, frozen: u32) -> (Vec<u8>, Stats, Option<Decisions>) {
    let mut st = Stats::default();
    let mut rec = Decisions { ir_end, ..Decisions::default() };
    let Some(ins) = decode(code, frozen) else { return (code.to_vec(), st, None) };
    let mut items: Vec<Item> = ins
        .iter()
        .map(|i| Item {
            k: i.k,
            emit: Emit::Orig(i.s, i.e),
            dead_drop: None,
        })
        .collect();
    for k in 0..4 {
        let before = items.len();
        st.rounds += 1;
        let mut flags = 0u8;
        let changed = round(code, &mut items, nparams, ir_end, &mut st, &mut flags, &mut rec);
        st.round_flags.push(flags);
        if !changed && items.len() == before {
            break;
        }
        if k == 3 {
            st.cap_hit = true;
        }
    }
    // every write of a decided local was decided; no `drop` of a dead set is left behind a push that the byte
    // peephole would still remove (the round cap) : the decisions then describe the whole rewrite
    let mut writes: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
    for i in &ins {
        if let K::Set(x) = i.k {
            *writes.entry(x).or_insert(0) += 1;
        }
    }
    st.declined = if rec.conflict {
        "conflict"
    } else if !rec.dec.keys().all(|x| rec.hits.get(x) == writes.get(x)) {
        "partial"
    } else {
        // a `drop` of a dead write that the peephole left behind a plain push: per local, all or none of its sites
        let mut left: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
        for w in items.windows(2) {
            if let (K::Get(_) | K::Const, Some(x)) = (w[0].k, w[1].dead_drop) {
                *left.entry(x).or_insert(0) += 1;
            }
        }
        let mut partial = false;
        for (x, n) in left {
            if rec.hits.get(&x) == Some(&n) && rec.dec.get(&x) == Some(&Dec::Drop) {
                rec.dec.insert(x, Dec::DropKeep);
            } else {
                partial = true;
            }
        }
        if partial {
            "dead-drop-left"
        } else {
            ""
        }
    };
    let ok = st.declined.is_empty();
    let out = write_out(code, &items);
    (out, st, ok.then_some(rec))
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

#[allow(clippy::too_many_arguments)]
fn round(code: &[u8], items: &mut Vec<Item>, nparams: u32, ir_end: u32, st: &mut Stats, flags: &mut u8, rec: &mut Decisions) -> bool {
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
                    rec.hit(x, Dec::Remat, true);
                    dead[i] = true;
                    dead[i + 1] = true;
                }
            }
            (K::Get(a), K::Set(b)) if b >= nparams && b != a && w(b) == 1 && ((a < nparams && w(a) == 0) || (a >= nparams && w(a) == 1)) => {
                alias_of.insert(b, a);
                note(st, b, 0);
                rec.hit(b, Dec::Alias(a), true);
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
                    it = Item { k: K::Const, emit: Emit::Orig(*s, *e), dead_drop: None };
                } else if t != x {
                    it = Item { k: K::Get(t), emit: Emit::Get(t), dead_drop: None };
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
                            rec.hit(x, Dec::Stack, false);
                            i += 2;
                            changed = true;
                            continue;
                        }
                        rec.hit(x, Dec::Tee, false);
                        out.push(Item { k: K::Tee(x), emit: Emit::Tee(x), dead_drop: None });
                        i += 2;
                        changed = true;
                        continue;
                    }
                }
            }
            if r2(x) == 0 && x >= nparams {
                note(st, x, 2);
                rec.hit(x, Dec::Drop, false);
                out.push(Item { k: K::Drop, emit: Emit::Drop, dead_drop: Some(x) });
                i += 1;
                changed = true;
                continue;
            }
        }
        if let K::Tee(x) = it.k {
            if r2(x) == 0 && x >= nparams {
                note(st, x, 2);
                // the pair that became this `tee` leaves its value on the stack: the same as rule B
                if x < ir_end {
                    rec.dec.insert(x, Dec::Stack);
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_of_a_written_once_local_is_an_alias_and_its_source_is_teed() {
        // local 0 is the parameter; locals 1.. belong to IR values (ir_end 6)
        let code: Vec<u8> = vec![
            0x20, 0x00, 0x10, 0xa8, 0x01, 0x21, 0x02, // get 0; call 168; set 2
            0x42, 0x20, 0x21, 0x03, // i64.const 32; set 3
            0x20, 0x03, 0x42, 0xc0, 0x00, 0x5a, 0x04, 0x40, 0x41, 0x04, 0x24, 0x00, 0x00, 0x0b, // get 3; i64.const 64; i64.ge_u; if ..end
            0x20, 0x02, 0x20, 0x03, 0x88, 0x21, 0x04, // get 2; get 3; i64.shr_u; set 4
            0x20, 0x04, 0x21, 0x05, // get 4; set 5
            0x20, 0x05, 0x42, 0xff, 0xff, 0xff, 0xff, 0x0f, 0x56, 0x04, 0x40, 0x41, 0x02, 0x24, 0x00, 0x00, 0x0b, // get 5; i64.const; gt_u; if
            0x20, 0x05, 0xa7, 0x21, 0x01, 0x20, 0x01, 0x0f, 0x00, // get 5; wrap; set 1; get 1; return; unreachable
        ];
        let (out, _, dec) = run(&code, 1, 6, 0);
        let dec = dec.expect("describes the rewrite");
        assert_eq!(dec.dec.get(&5), Some(&Dec::Alias(4)), "{:?}", dec.dec);
        assert_eq!(dec.dec.get(&4), Some(&Dec::Tee), "{:?}", dec.dec);
        assert!(out.contains(&0x22), "a tee in the output: {out:?}");
    }

    #[test]
    fn dead_copy_of_a_value_leaves_a_drop_of_the_source() {
        // x = load; y = x (dead): v1 ends with `load; drop`
        let code: Vec<u8> = vec![0x20, 0x00, 0x28, 0x02, 0x00, 0x21, 0x02, 0x20, 0x02, 0x21, 0x03, 0x00];
        let (out, _, dec) = run(&code, 1, 4, 0);
        let dec = dec.expect("describes the rewrite");
        eprintln!("{:?} {:?}", dec.dec, out);
        assert_eq!(dec.dec.get(&3), Some(&Dec::Alias(2)));
        assert_eq!(dec.dec.get(&2), Some(&Dec::Drop));
    }
}
