//! A function body under construction: instruction bytes plus the local
//! declarations (parameters first, then declared locals in allocation order).

use wasm_encoder::{Function, InstructionSink, MemArg, ValType};

/// Memory access flavours the ABI uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mem {
    U8,
    I8,
    U16,
    I16,
    I32,
    I64,
    F32,
    F64,
}

impl Mem {
    pub(crate) fn size(self) -> u32 {
        match self {
            Mem::U8 | Mem::I8 => 1,
            Mem::U16 | Mem::I16 => 2,
            Mem::I32 | Mem::F32 => 4,
            Mem::I64 | Mem::F64 => 8,
        }
    }
    pub(crate) fn align_log2(self) -> u32 {
        match self.size() {
            1 => 0,
            2 => 1,
            4 => 2,
            _ => 3,
        }
    }
}

/// What emitting the reads and writes of one local means (stage 8.IR2 slice S2): the Wasm form of an
/// [`oxiscript_ir::place::Place`]. Locals without an entry are `Slot`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    Slot,
    Remat,
    Alias(u32),
    Stack,
    Tee,
    Drop,
    /// `drop` after the write's value, never taking the push back
    DropKeep,
}

/// The kind of the last instruction emitted.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Last {
    /// `local.get` or a constant: the push a dead write can take back
    Push,
    Const,
    Other,
}

pub(crate) struct Body {
    pub(crate) code: Vec<u8>,
    nparams: u32,
    locals: Vec<ValType>,
    /// first local index that is a code-generator temporary (locals below belong to IR values, see `peephole::Stats`)
    ir_end: u32,
    /// the placement of each local (empty: every local is a `Slot`)
    acts: Vec<Act>,
    /// the bytes of the constant of every `Remat` local, taken from its definition
    remat: std::collections::HashMap<u32, Vec<u8>>,
    /// a local whose next read is already on the operand stack: (local, code length after its definition)
    skip: Vec<(u32, usize)>,
    /// the `skip` that the last read consumed, while nothing was emitted since: a write that takes back "the last
    /// push" (a copy or a dead write) takes that read back
    consumed: Vec<(u32, usize)>,
    /// offsets at which an emitting call began (every one is an instruction boundary)
    bounds: Vec<usize>,
    /// a placement decision could not be carried out (the caller emits again without placement)
    broken: bool,
    /// code offsets of reads of `Stack` values that were not on top (they must be taken back)
    loose: Vec<usize>,
    /// which decision failed (for the recorder)
    pub(crate) why_broken: &'static str,
}

impl Body {
    pub(crate) fn new(nparams: usize) -> Body {
        Body {
            code: Vec::new(),
            nparams: nparams as u32,
            locals: Vec::new(),
            ir_end: u32::MAX,
            acts: Vec::new(),
            remat: std::collections::HashMap::new(),
            skip: Vec::new(),
            consumed: Vec::new(),
            bounds: Vec::new(),
            broken: false,
            why_broken: "",
            loose: Vec::new(),
        }
    }

    /// Emit with these placements (`acts[local]`; shorter than the locals: the rest are `Slot`).
    pub(crate) fn set_acts(&mut self, acts: Vec<Act>) {
        self.acts = acts;
    }

    /// First local index that is a code-generator temporary.
    pub(crate) fn ir_end(&self) -> u32 {
        self.ir_end
    }

    /// Locals whose value is still waiting on the operand stack for a read (empty when all decisions were carried out).
    #[cfg(feature = "ir2-diff")]
    pub(crate) fn pending(&self) -> Vec<u32> {
        self.skip.iter().map(|s| s.0).collect()
    }

    /// Every placement decision was carried out.
    pub(crate) fn consistent(&self) -> bool {
        !self.broken && self.skip.is_empty() && self.loose.is_empty()
    }

    fn act(&self, l: u32) -> Act {
        self.acts.get(l as usize).copied().unwrap_or(Act::Slot)
    }

    /// The last instruction emitted and where it starts, found by decoding from the last call that emitted.
    fn last(&self) -> Option<(usize, Last)> {
        use wasmparser::{BinaryReader, Operator, OperatorsReader};
        let len = self.code.len();
        let from = *self.bounds.iter().rev().find(|b| **b < len)?;
        let mut r = OperatorsReader::new(BinaryReader::new(&self.code[from..], 0));
        let mut last = None;
        while !r.eof() {
            let s = r.original_position() as usize;
            let op = r.read().ok()?;
            let k = match op {
                Operator::LocalGet { .. } => Last::Push,
                Operator::I32Const { .. } | Operator::I64Const { .. } | Operator::F32Const { .. } | Operator::F64Const { .. } => Last::Const,
                _ => Last::Other,
            };
            last = Some((from + s, k));
        }
        last
    }

    /// Take back the last instruction (a push a dead or aliased write made unnecessary), if it is of the kind
    /// `want`. Returns its bytes. With `unread`, a read that took the value off the pending stack counts as that
    /// instruction and is given back (the copy `get x; set y` of an alias took `x` first).
    fn retract(&mut self, want: impl Fn(Last) -> bool, unread: bool) -> Option<Vec<u8>> {
        if let (true, Some(&(x, pos))) = (unread, self.consumed.last()) {
            if pos == self.code.len() && want(Last::Push) {
                self.consumed.pop();
                self.skip.push((x, pos));
                return Some(Vec::new());
            }
        }
        let (start, k) = self.last()?;
        if !want(k) {
            return None;
        }
        let bytes = self.code[start..].to_vec();
        self.code.truncate(start);
        while self.bounds.last().is_some_and(|b| *b > start) {
            self.bounds.pop();
        }
        while self.loose.last().is_some_and(|p| *p >= start) {
            self.loose.pop();
        }
        Some(bytes)
    }

    /// Everything declared so far belongs to IR values; later locals are code-generator temporaries.
    pub(crate) fn mark_ir_end(&mut self) {
        self.ir_end = self.nparams + self.locals.len() as u32;
    }

    pub(crate) fn s(&mut self) -> InstructionSink<'_> {
        self.bounds.push(self.code.len());
        InstructionSink::new(&mut self.code)
    }

    /// Declare a fresh local; returns its index.
    pub(crate) fn local(&mut self, t: ValType) -> u32 {
        self.locals.push(t);
        self.nparams + self.locals.len() as u32 - 1
    }

    pub(crate) fn code_len(&self) -> usize {
        self.code.len()
    }

    /// The local-variable peephole over the body (stage 8.Perf slice 1): the new code and what it did.
    #[cfg(feature = "ir2-diff")]
    pub(crate) fn peephole(&self) -> (Vec<u8>, crate::peephole::Stats) {
        crate::peephole::optimize_stats(&self.code, self.nparams, self.ir_end)
    }

    /// The peephole over a body emitted from a placement: the locals of IR values are not touched (everything the
    /// peephole would do to them was done by the placement), only the code generator's temporaries are.
    pub(crate) fn peephole_temporaries(&self) -> (Vec<u8>, crate::peephole::Stats) {
        crate::peephole::optimize_temporaries(&self.code, self.nparams, self.ir_end)
    }

    /// The decisions of the peephole about the locals of IR values, with the code it gives (see `place::place_wasm`).
    pub(crate) fn peephole_decide(&self) -> (Vec<u8>, crate::peephole::Stats, Option<crate::peephole::Decisions>) {
        crate::peephole::run(&self.code, self.nparams, self.ir_end, 0)
    }

    /// Do both bodies declare the same locals (the precondition of swapping their code)?
    pub(crate) fn same_locals(&self, other: &Body) -> bool {
        self.nparams == other.nparams && self.locals == other.locals
    }

    /// Replace the code by `code` (what the peephole made of it) and finish: with `reuse`,
    /// [`crate::localalloc::reuse`] shares Wasm locals between values whose live ranges are disjoint.
    /// Returns the function and the number of declared (non-parameter) locals it ended with.
    pub(crate) fn finish_code(mut self, code: Vec<u8>, reuse: bool) -> (Function, usize) {
        self.code = code;
        if reuse {
            if let Some(a) = crate::localalloc::reuse(&self.code, self.nparams, &self.locals) {
                self.code = a.code;
                self.locals = a.locals;
            }
        }
        let n = self.locals.len();
        (self.finish(), n)
    }

    pub(crate) fn finish(mut self) -> Function {
        self.s().end();
        let mut f = Function::new_with_locals_types(self.locals.iter().copied());
        f.raw(self.code.iter().copied());
        f
    }

    // ---- memory ----
    fn ma(offset: u32, m: Mem) -> MemArg {
        MemArg {
            offset: u64::from(offset),
            align: m.align_log2(),
            target: wasm_encoder::MemArgTarget::Memory(0),
            ordering: None,
        }
    }

    pub(crate) fn load(&mut self, m: Mem, offset: u32) -> &mut Self {
        let a = Self::ma(offset, m);
        let mut s = self.s();
        match m {
            Mem::U8 => s.i32_load8_u(a),
            Mem::I8 => s.i32_load8_s(a),
            Mem::U16 => s.i32_load16_u(a),
            Mem::I16 => s.i32_load16_s(a),
            Mem::I32 => s.i32_load(a),
            Mem::I64 => s.i64_load(a),
            Mem::F32 => s.f32_load(a),
            Mem::F64 => s.f64_load(a),
        };
        self
    }

    pub(crate) fn store(&mut self, m: Mem, offset: u32) -> &mut Self {
        let a = Self::ma(offset, m);
        let mut s = self.s();
        match m {
            Mem::U8 | Mem::I8 => s.i32_store8(a),
            Mem::U16 | Mem::I16 => s.i32_store16(a),
            Mem::I32 => s.i32_store(a),
            Mem::I64 => s.i64_store(a),
            Mem::F32 => s.f32_store(a),
            Mem::F64 => s.f64_store(a),
        };
        self
    }

    // ---- tiny conveniences ----
    /// Read local `l`: a `local.get`, its constant, its alias target, or nothing when the value is already on the stack.
    pub(crate) fn get(&mut self, l: u32) -> &mut Self {
        let mut l = l;
        let mut n = 0;
        while let Act::Alias(t) = self.act(l) {
            l = t;
            n += 1;
            if n > 64 {
                break;
            }
        }
        if let Some(&(x, pos)) = self.skip.last() {
            if x == l {
                self.skip.pop();
                self.consumed.push((x, pos));
                if self.code.len() != pos {
                    self.broken = true;
                    self.why_broken = "skip: not adjacent";
                }
                return self;
            }
        }
        if self.act(l) == Act::Stack {
            // a value that is only ever on the operand stack and is not on top of it: this read must be the push that a
            // copy or a dead write takes back (checked by `consistent`)
            self.loose.push(self.code.len());
        }
        if self.act(l) == Act::Remat {
            if let Some(bytes) = self.remat.get(&l).cloned() {
                self.bounds.push(self.code.len());
                self.code.extend_from_slice(&bytes);
                return self;
            }
            self.broken = true;
            self.why_broken = "remat: no constant";
        }
        self.s().local_get(l);
        self
    }
    /// Write local `l` from the top of the stack according to its placement.
    pub(crate) fn set(&mut self, l: u32) -> &mut Self {
        match self.act(l) {
            Act::Slot => {
                self.s().local_set(l);
            }
            Act::Remat => match self.retract(|k| k == Last::Const, false) {
                Some(bytes) => {
                    self.remat.insert(l, bytes);
                }
                None => {
                    self.broken = true;
                    self.why_broken = "remat: no constant before the write";
                    self.s().local_set(l);
                }
            },
            Act::Alias(_) => {
                if self.retract(|k| k != Last::Other, true).is_none() {
                    self.broken = true;
                    self.why_broken = "alias: no push before the write";
                    self.s().local_set(l);
                }
            }
            Act::Drop => {
                if self.retract(|k| k != Last::Other, false).is_none() {
                    self.s().drop();
                }
            }
            Act::DropKeep => {
                self.s().drop();
            }
            Act::Stack => self.mark_skip(l),
            Act::Tee => {
                self.s().local_tee(l);
                self.mark_skip(l);
            }
        }
        self
    }
    fn mark_skip(&mut self, l: u32) {
        self.skip.push((l, self.code.len()));
    }
    pub(crate) fn tee(&mut self, l: u32) -> &mut Self {
        debug_assert!(self.act(l) == Act::Slot, "tee of a placed local");
        self.s().local_tee(l);
        self
    }
    pub(crate) fn i32c(&mut self, v: i32) -> &mut Self {
        self.s().i32_const(v);
        self
    }
    pub(crate) fn i64c(&mut self, v: i64) -> &mut Self {
        self.s().i64_const(v);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// body with one parameter (local 0) and `n` i32 locals (1..=n), the given placements
    fn body(n: usize, acts: &[(u32, Act)]) -> Body {
        let mut b = Body::new(1);
        for _ in 0..n {
            b.local(ValType::I32);
        }
        b.mark_ir_end();
        let mut v = vec![Act::Slot; n + 1];
        for (l, a) in acts {
            v[*l as usize] = *a;
        }
        b.set_acts(v);
        b
    }

    #[test]
    fn slot_is_get_and_set() {
        let mut b = body(2, &[]);
        b.get(0).set(1).get(1).set(2);
        assert_eq!(b.code, [0x20, 0, 0x21, 1, 0x20, 1, 0x21, 2]);
        assert!(b.consistent());
    }

    #[test]
    fn remat_takes_the_constant_back_and_rewrites_the_reads() {
        let mut b = body(2, &[(1, Act::Remat)]);
        b.i32c(7).set(1).get(1).set(2);
        assert_eq!(b.code, [0x41, 7, 0x21, 2], "const 7; set 2");
        assert!(b.consistent());
    }

    #[test]
    fn alias_takes_the_copy_back() {
        let mut b = body(3, &[(2, Act::Alias(1))]);
        b.get(0).set(1).get(1).set(2).get(2).set(3);
        assert_eq!(b.code, [0x20, 0, 0x21, 1, 0x20, 1, 0x21, 3], "get 0; set 1; get 1; set 3");
        assert!(b.consistent());
    }

    #[test]
    fn stack_and_tee_consume_the_next_read() {
        let mut b = body(2, &[(1, Act::Stack), (2, Act::Tee)]);
        // `set 1; get 1` leave the value on the stack; `set 2; get 2` is a tee, later reads are plain
        b.get(0).set(1).get(1).set(2).get(2).get(2);
        assert_eq!(b.code, [0x20, 0, 0x22, 2, 0x20, 2]);
        assert!(b.consistent());
    }

    #[test]
    fn stack_whose_read_never_comes_is_inconsistent() {
        let mut b = body(1, &[(1, Act::Stack)]);
        b.get(0).set(1);
        assert!(!b.consistent());
    }

    #[test]
    fn drop_takes_a_plain_push_back_and_otherwise_drops() {
        let mut b = body(2, &[(1, Act::Drop), (2, Act::Drop)]);
        b.get(0).set(1);
        assert!(b.code.is_empty(), "get 0; set 1 (dead): nothing");
        b.s().i32_load(MemArg { offset: 0, align: 2, target: wasm_encoder::MemArgTarget::Memory(0), ordering: None });
        b.set(2);
        assert_eq!(*b.code.last().unwrap(), 0x1a, "a load result is dropped");
    }

    #[test]
    fn drop_keep_never_takes_the_push_back() {
        let mut b = body(1, &[(1, Act::DropKeep)]);
        b.get(0).set(1);
        assert_eq!(b.code, [0x20, 0, 0x1a]);
    }
}
