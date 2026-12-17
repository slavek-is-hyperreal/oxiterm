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

/// What emitting the reads and writes of one local means (stage 8.IR2 slice S2/S3): the Wasm form of an
/// [`oxiscript_ir::place::Place`]. Locals without an entry are `Slot`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    Slot,
    Remat,
    Alias(u32),
    Stack,
    Tee,
    Drop,
}

/// One event of the code generator's use of locals, in emission order (stage 8.IR2 slice S3): what the placement model
/// of [`crate::place`] reads, and what the emitting pass records to check itself against that model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum E {
    Get(u32),
    /// a `local.set`; the flag: the write of a block parameter on an edge (`moves`)
    Set(u32, bool),
    Tee(u32, bool),
    /// a constant push, a `drop`, any other instruction (a barrier: nothing moves across it)
    Const,
    Drop,
    Other,
    // markers: no instruction, transparent to the placement model
    BlockBegin(u32),
    BlockEnd,
    ArmBegin,
    ArmEnd,
    /// control leaves for the block (after the edge's parameter writes)
    Edge(u32),
}

/// How a body is built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// real Wasm locals, every read and write emitted (helpers, wrappers, the v1 pipeline)
    Plain,
    /// virtual locals (one per IR value, one per code-generator temporary per instruction), nothing but events recorded
    Profile,
    /// virtual locals mapped to Wasm locals (the slots), placements carried out, events recorded
    Emit,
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
    mode: Mode,
    /// virtual locals: the type of each
    vtypes: Vec<ValType>,
    /// `Emit`: the Wasm local of each virtual local (`u32::MAX`: none)
    map: Vec<u32>,
    /// `Emit`: the next virtual local a code-generator temporary takes (the profile pass created them in this order)
    cursor: u32,
    /// the events (`Profile`: the input of the placement; `Emit`: what was emitted)
    events: Vec<E>,
    /// the placement of each local (empty: every local is a `Slot`)
    acts: Vec<Act>,
    /// the write sites (local, ordinal among its writes) that are a `tee` (the writes of a `Tee` local not listed are
    /// plain), and how many writes of each local were made so far
    tee_sites: std::collections::HashSet<(u32, u32)>,
    wcount: std::collections::HashMap<u32, u32>,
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
    /// code offsets of reads that were not on top of the operand stack when they were made (the instructions after
    /// the value must be taken back by a later copy or dead write)
    loose: Vec<usize>,
    /// which decision failed (for the recorder)
    pub(crate) why_broken: &'static str,
    /// `Emit`: (start, end, origin) of every instruction and terminator emitted (8.IR2 S6, `origin.rs`)
    pub(crate) origins: Vec<(usize, usize, crate::origin::Origin)>,
}

impl Body {
    pub(crate) fn new(nparams: usize) -> Body {
        Body {
            code: Vec::new(),
            nparams: nparams as u32,
            locals: Vec::new(),
            mode: Mode::Plain,
            vtypes: Vec::new(),
            map: Vec::new(),
            cursor: 0,
            events: Vec::new(),
            acts: Vec::new(),
            tee_sites: std::collections::HashSet::new(),
            wcount: std::collections::HashMap::new(),
            remat: std::collections::HashMap::new(),
            skip: Vec::new(),
            consumed: Vec::new(),
            bounds: Vec::new(),
            broken: false,
            why_broken: "",
            loose: Vec::new(),
            origins: Vec::new(),
        }
    }

    /// A body in virtual locals (`vtypes`: the type of each) that only records events.
    pub(crate) fn profile(nparams: usize, vtypes: Vec<ValType>) -> Body {
        let mut b = Body::new(nparams);
        b.mode = Mode::Profile;
        b.vtypes = vtypes;
        b
    }

    /// A body that emits: virtual local `v` is Wasm local `map[v]`, `locals` are the declared (non-parameter) locals,
    /// `acts[v]` says what its reads and writes do; the temporaries are virtual locals `first_temp` and up.
    pub(crate) fn emitting(
        nparams: usize,
        vtypes: Vec<ValType>,
        map: Vec<u32>,
        locals: Vec<ValType>,
        acts: Vec<Act>,
        tee_sites: std::collections::HashSet<(u32, u32)>,
        first_temp: u32,
    ) -> Body {
        let mut b = Body::new(nparams);
        b.mode = Mode::Emit;
        b.vtypes = vtypes;
        b.map = map;
        b.locals = locals;
        b.acts = acts;
        b.cursor = first_temp;
        b.tee_sites = tee_sites;
        b
    }

    pub(crate) fn is_emit(&self) -> bool {
        self.mode == Mode::Emit
    }

    pub(crate) fn is_virtual(&self) -> bool {
        self.mode != Mode::Plain
    }

    pub(crate) fn vtypes(&self) -> &[ValType] {
        &self.vtypes
    }

    pub(crate) fn events(&self) -> &[E] {
        &self.events
    }

    pub(crate) fn take_events(&mut self) -> Vec<E> {
        std::mem::take(&mut self.events)
    }

    /// Every placement decision was carried out.
    pub(crate) fn consistent(&self) -> bool {
        !self.broken && self.skip.is_empty() && self.loose.is_empty()
    }

    fn act(&self, l: u32) -> Act {
        self.acts.get(l as usize).copied().unwrap_or(Act::Slot)
    }

    /// The Wasm local of virtual local `l` (itself in `Plain`); `None` for a local without storage.
    fn w(&self, l: u32) -> Option<u32> {
        if self.mode != Mode::Emit {
            return Some(l);
        }
        self.map.get(l as usize).copied().filter(|w| *w != u32::MAX)
    }

    /// The Wasm local a write goes to; a write to a local without storage is a decision that cannot be carried out.
    fn slot_of(&mut self, l: u32) -> u32 {
        match self.w(l) {
            Some(w) => w,
            None => {
                self.broken = true;
                self.why_broken = "a write to a local without a slot";
                0
            }
        }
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
        if bytes.first() == Some(&0x20) {
            // the read that was emitted is gone: so is its event
            if let Some(i) = self.events.iter().rposition(|e| matches!(e, E::Get(_))) {
                self.events.remove(i);
            }
        }
        Some(bytes)
    }

    pub(crate) fn s(&mut self) -> InstructionSink<'_> {
        if self.mode == Mode::Profile {
            self.events.push(E::Other);
            self.code.clear();
        } else {
            self.bounds.push(self.code.len());
        }
        InstructionSink::new(&mut self.code)
    }

    /// Declare a fresh local; returns its index. In a virtual body: a new virtual local (a code-generator temporary).
    pub(crate) fn local(&mut self, t: ValType) -> u32 {
        if self.mode == Mode::Profile {
            self.vtypes.push(t);
            return self.vtypes.len() as u32 - 1;
        }
        if self.mode == Mode::Emit {
            let v = self.cursor;
            self.cursor += 1;
            if self.vtypes.get(v as usize) != Some(&t) {
                self.broken = true;
                self.why_broken = "the temporaries of the two passes differ";
            }
            return v;
        }
        self.locals.push(t);
        self.nparams + self.locals.len() as u32 - 1
    }

    pub(crate) fn code_len(&self) -> usize {
        self.code.len()
    }

    /// A marker (no instruction): recorded in virtual bodies, ignored in `Plain`.
    pub(crate) fn mark(&mut self, e: E) {
        if self.is_virtual() {
            self.events.push(e);
        }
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
        self.finish_no_end()
    }

    fn finish_no_end(self) -> Function {
        let mut f = Function::new_with_locals_types(self.locals.iter().copied());
        f.raw(self.code.iter().copied());
        f
    }

    /// Finish an emitting body: the function and its number of declared locals.
    pub(crate) fn finish_emitted(mut self, name: &str, record: bool) -> (Function, usize, Option<crate::origin::FuncOrigins>) {
        let n = self.locals.len();
        let raw = std::mem::take(&mut self.origins);
        self.s().end();
        let o = record.then(|| crate::origin::tile(name, &raw, &self.code));
        (self.finish_no_end(), n, o)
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
        match self.mode {
            Mode::Plain => {
                self.s().local_get(l);
                return self;
            }
            Mode::Profile => {
                self.events.push(E::Get(l));
                return self;
            }
            Mode::Emit => {}
        }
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
                    // not on top of the stack now: the instructions after the value must be taken back by a later
                    // copy or dead write (`consistent` checks that they were)
                    self.loose.push(self.code.len());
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
        let w = match self.w(l) {
            Some(w) => w,
            None => {
                // a read of a value that has no storage (a dead value, one that was taken off the stack): it is only
                // right when a later copy or dead write takes the instruction back (`consistent` checks that)
                self.loose.push(self.code.len());
                0
            }
        };
        self.events.push(E::Get(l));
        self.s().local_get(w);
        self
    }
    /// Write local `l` from the top of the stack according to its placement.
    pub(crate) fn set(&mut self, l: u32) -> &mut Self {
        self.set_inner(l, false)
    }
    /// The same for the write of a block parameter on an edge.
    pub(crate) fn set_edge(&mut self, l: u32) -> &mut Self {
        self.set_inner(l, true)
    }
    fn set_inner(&mut self, l: u32, edge: bool) -> &mut Self {
        match self.mode {
            Mode::Plain => {
                self.s().local_set(l);
                return self;
            }
            Mode::Profile => {
                self.events.push(E::Set(l, edge));
                return self;
            }
            Mode::Emit => {}
        }
        let ord = self.next_write(l);
        match self.act(l) {
            Act::Tee if !self.tee_sites.contains(&(l, ord)) => {
                let w = self.slot_of(l);
                self.events.push(E::Set(l, edge));
                self.s().local_set(w);
            }
            Act::Slot => {
                let w = self.slot_of(l);
                self.events.push(E::Set(l, edge));
                self.s().local_set(w);
            }
            Act::Remat => match self.retract(|k| k == Last::Const, false) {
                Some(bytes) => {
                    self.remat.insert(l, bytes);
                }
                None => {
                    self.broken = true;
                    self.why_broken = "remat: no constant before the write";
                }
            },
            Act::Alias(_) => {
                if self.retract(|k| k != Last::Other, true).is_none() {
                    self.broken = true;
                    self.why_broken = "alias: no push before the write";
                }
            }
            Act::Drop => {
                if self.retract(|k| k != Last::Other, false).is_none() {
                    self.s().drop();
                }
            }
            Act::Stack => self.mark_skip(l),
            Act::Tee => {
                let w = self.slot_of(l);
                self.events.push(E::Tee(l, edge));
                self.s().local_tee(w);
                self.mark_skip(l);
            }
        }
        self
    }
    /// The ordinal of the write about to be made among the writes of `l`.
    fn next_write(&mut self, l: u32) -> u32 {
        let c = self.wcount.entry(l).or_insert(0);
        *c += 1;
        *c - 1
    }
    fn mark_skip(&mut self, l: u32) {
        self.skip.push((l, self.code.len()));
    }
    /// The code generator's own `local.tee` of a temporary.
    pub(crate) fn tee(&mut self, l: u32) -> &mut Self {
        match self.mode {
            Mode::Plain => {
                self.s().local_tee(l);
            }
            Mode::Profile => {
                self.events.push(E::Tee(l, false));
            }
            Mode::Emit => match self.act(l) {
                Act::Slot | Act::Tee => {
                    self.next_write(l);
                    let w = self.slot_of(l);
                    self.events.push(E::Tee(l, false));
                    self.s().local_tee(w);
                }
                // nobody reads it: the value just stays on the stack
                Act::Stack => {}
                _ => {
                    self.broken = true;
                    self.why_broken = "tee of a placed local";
                }
            },
        }
        self
    }
    pub(crate) fn i32c(&mut self, v: i32) -> &mut Self {
        if self.mode == Mode::Profile {
            self.events.push(E::Const);
            return self;
        }
        self.s().i32_const(v);
        self
    }
    pub(crate) fn i64c(&mut self, v: i64) -> &mut Self {
        if self.mode == Mode::Profile {
            self.events.push(E::Const);
            return self;
        }
        self.s().i64_const(v);
        self
    }
    pub(crate) fn f32c(&mut self, bits: u32) -> &mut Self {
        if self.mode == Mode::Profile {
            self.events.push(E::Const);
            return self;
        }
        self.s().f32_const(wasm_encoder::Ieee32::new(bits));
        self
    }
    pub(crate) fn f64c(&mut self, bits: u64) -> &mut Self {
        if self.mode == Mode::Profile {
            self.events.push(E::Const);
            return self;
        }
        self.s().f64_const(wasm_encoder::Ieee64::new(bits));
        self
    }
    /// A `drop` (the placement model knows it: it is what a dead write leaves behind a push).
    pub(crate) fn drop_(&mut self) -> &mut Self {
        if self.mode == Mode::Profile {
            self.events.push(E::Drop);
            return self;
        }
        self.s().drop();
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// body with one parameter (local 0) and `n` i32 locals (1..=n), the given placements; virtual local = Wasm local
    fn body(n: usize, acts: &[(u32, Act)]) -> Body {
        let mut v = vec![Act::Slot; n + 1];
        for (l, a) in acts {
            v[*l as usize] = *a;
        }
        let map: Vec<u32> = (0..=n as u32).collect();
        {
        let sites = (0..=n as u32).map(|l| (l, 0)).collect();
        Body::emitting(1, vec![ValType::I32; n + 1], map, vec![ValType::I32; n], v, sites, n as u32 + 1)
    }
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
    fn a_read_below_a_push_that_a_later_copy_takes_back_is_consistent() {
        // `tee x; get y; get x; set p(alias of x); set q(alias of y)`: the stack holds x under y at the second read, the
        // copies take both back
        let mut b = body(4, &[(1, Act::Tee), (3, Act::Alias(1)), (4, Act::Alias(2))]);
        b.get(0).set(1).get(2).get(1).set(3).set(4).get(3);
        assert!(b.consistent(), "{:?}", b.why_broken);
        assert_eq!(b.code, [0x20, 0, 0x22, 1]);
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
    fn a_tee_nobody_reads_leaves_the_value_on_the_stack() {
        let mut b = body(1, &[(1, Act::Stack)]);
        b.get(0).tee(1);
        assert_eq!(b.code, [0x20, 0]);
    }
}
