//! The typed error record of an awaited host member (stage 8.4, G2): `async fn f(..) -> result<T, Record>;`
//! in an IDL. The ABI is unchanged (`Done(op, status, value)`), the lowering makes the record when the
//! status is not 0: `status` and `value` come from the completion, every other field is pulled by an
//! ordinary `fn pull(id: i32) -> result<str>` of the interface with the completion's `value`.
//! A status that is not a named member of the enum of the `status` field (the last member is the
//! catch-all) means "nothing was pulled to say anything": no pull is made, strings are `""` / `null`
//! and the `value` field is `-1`.

use crate::fb::tgt;
use crate::fx::Fx;
use oxiscript_abi::idl::{IdlFieldTy, IdlRecord, IdlSource};
use oxiscript_check::Ty;
use oxiscript_ir::{BinOp as IrBin, CmpOp, FieldRef, Op, Ovf, Terminator, Ty as It, TypeRef, ValueId};

/// What the lowering needs to build the error record of one awaited member.
#[derive(Clone)]
pub(crate) struct ErrCtx {
    pub rec: IdlRecord,
    /// The language type of the record (`TyKind::Adt(struct def)`).
    pub ty: Ty,
    /// Index of the interface in `Lowerer::interfaces`.
    pub iface: usize,
    /// The capability handle the pulls are called on.
    pub hv: ValueId,
    /// The completion's `value` (the failure id).
    pub val: ValueId,
}

impl<'l, 'c, 'a> Fx<'l, 'c, 'a> {
    /// The record (an owned reference) for a completion whose status `st` is not 0.
    pub(crate) fn error_record(&mut self, c: &ErrCtx, st: ValueId) -> ValueId {
        let d = match self.kind(c.ty) {
            oxiscript_check::TyKind::Adt(d, _) => d,
            _ => {
                self.unsupported("an error record that is not a struct", oxiscript_syntax::Span::DUMMY);
                return st;
            }
        };
        let sname = self.lw.struct_name(d, &[]);
        // is the status one of the named (non catch-all) members of the enum of the `status` field?
        let members: Vec<(String, i32)> = c
            .rec
            .fields
            .iter()
            .find(|f| f.source == IdlSource::Status)
            .and_then(|f| match &f.ty {
                IdlFieldTy::Enum(en) => self.lw.interfaces[c.iface].enums.iter().find(|e| e.name == *en).map(|e| e.members.clone()),
                _ => None,
            })
            .unwrap_or_default();
        let Some(((_, catch_all), named_members)) = members.split_last().map(|(l, r)| (l.clone(), r.to_vec())) else {
            self.unsupported("an error record without a status enum", oxiscript_syntax::Span::DUMMY);
            return st;
        };
        let mut named = self.const_bool(false);
        for (_, v) in &named_members {
            let k = self.const_i32(i128::from(*v));
            let eq = self.fb.emit1(Op::Cmp { op: CmpOp::Eq, a: st, b: k }, It::Bool);
            named = self.fb.emit1(Op::Bin { op: IrBin::Or, ovf: Ovf::Trap, a: named, b: eq }, It::Bool);
        }
        let mut vals: Vec<(String, ValueId)> = Vec::new();
        for f in &c.rec.fields {
            let v = match (&f.source, &f.ty) {
                (IdlSource::Status, _) => {
                    let catch = self.const_i32(i128::from(catch_all));
                    self.fb.emit1(Op::Select { cond: named, a: st, b: catch }, It::I32)
                }
                (IdlSource::Value, _) => {
                    let none = self.const_i32(-1);
                    self.fb.emit1(Op::Select { cond: named, a: c.val, b: none }, It::I32)
                }
                (IdlSource::Pull(fname), ty) => {
                    let Some(func) = self.lw.interfaces[c.iface].find_fn(fname).cloned() else {
                        self.unsupported("an error record field pulled by a function the interface does not declare", oxiscript_syntax::Span::DUMMY);
                        return st;
                    };
                    let sym = self.lw.host_import(c.iface, &func);
                    self.pull_str(sym, vec![c.hv, c.val], named, matches!(ty, IdlFieldTy::OptStr))
                }
            };
            vals.push((f.name.clone(), v));
        }
        let obj = self.fb.emit1(Op::Alloc(TypeRef { ty: sname.clone(), variant: None }), It::Ref(sname.clone()));
        for (name, v) in vals {
            self.fb.emit0(Op::SetField { field: FieldRef { ty: sname.clone(), variant: None, field: name }, obj, val: v, init: true });
        }
        obj
    }

    /// `str` (or `str?`) pulled with `sym(args.., out buffer)` when `cond` holds, `""` (`null`) when it does not or
    /// when the host answers an error. The out-buffer protocol of `out_buffer_call` (64 bytes, a bigger one
    /// on status 1, at most 4 tries). The result is owned.
    fn pull_str(&mut self, sym: String, argv: Vec<ValueId>, cond: ValueId, nullable: bool) -> ValueId {
        let sty = if nullable { It::Opt(Box::new(It::Str)) } else { It::Str };
        let jb = self.new_block("pjoin");
        let res = self.fb.block_param(jb, "s", sty.clone());
        let go = self.new_block("pgo");
        let skip = self.new_block("pskip");
        self.fb.term(Terminator::BrIf { cond, then: tgt(go, &[]), els: tgt(skip, &[]) });
        self.start_block(skip);
        let none = self.empty_pull(nullable);
        self.fb.term(Terminator::Br(tgt(jb, &[none])));
        self.start_block(go);
        let cap0 = self.const_i32(64);
        let tries0 = self.const_i32(0);
        let lp = self.new_block("pbuf");
        let cap = self.fb.block_param(lp, "cap", It::I32);
        let tries = self.fb.block_param(lp, "tries", It::I32);
        self.fb.term(Terminator::Br(tgt(lp, &[cap0, tries0])));
        self.start_block(lp);
        let buf = self.fb.emit1(Op::ArrayNew { len: cap }, It::Array(Box::new(It::U8)));
        let mut a = argv;
        a.push(buf);
        let vs = self.fb.emit(Op::Call { callee: sym, args: a }, &[It::I32, It::I32]);
        let (st, len) = (vs[0], vs[1]);
        let zero = self.const_i32(0);
        let is_ok = self.fb.emit1(Op::Cmp { op: CmpOp::Eq, a: st, b: zero }, It::Bool);
        let okb = self.new_block("pok");
        let chk = self.new_block("pchk");
        self.fb.term(Terminator::BrIf { cond: is_ok, then: tgt(okb, &[]), els: tgt(chk, &[]) });
        self.start_block(okb);
        let s = self.fb.emit1(Op::StrFromUtf8 { bytes: buf, len }, It::Str);
        self.release(buf);
        let sv = if nullable { self.fb.emit1(Op::Opt { val: s }, sty.clone()) } else { s };
        self.fb.term(Terminator::Br(tgt(jb, &[sv])));
        self.start_block(chk);
        self.release(buf);
        let one = self.const_i32(1);
        let is_small = self.fb.emit1(Op::Cmp { op: CmpOp::Eq, a: st, b: one }, It::Bool);
        let four = self.const_i32(4);
        let few = self.fb.emit1(Op::Cmp { op: CmpOp::Lt, a: tries, b: four }, It::Bool);
        let can = self.fb.emit1(Op::Bin { op: IrBin::And, ovf: Ovf::Trap, a: is_small, b: few }, It::Bool);
        let retry = self.new_block("pretry");
        let fail = self.new_block("pfail");
        self.fb.term(Terminator::BrIf { cond: can, then: tgt(retry, &[]), els: tgt(fail, &[]) });
        self.start_block(retry);
        let bigger = self.fb.emit1(Op::Cmp { op: CmpOp::Gt, a: len, b: cap }, It::Bool);
        let two = self.const_i32(2);
        let dbl = self.fb.emit1(Op::Bin { op: IrBin::Mul, ovf: Ovf::Wrap, a: cap, b: two }, It::I32);
        let ncap = self.fb.emit1(Op::Select { cond: bigger, a: len, b: dbl }, It::I32);
        let t1 = self.fb.emit1(Op::Bin { op: IrBin::Add, ovf: Ovf::Trap, a: tries, b: one }, It::I32);
        self.fb.term(Terminator::Br(tgt(lp, &[ncap, t1])));
        self.start_block(fail);
        let none = self.empty_pull(nullable);
        self.fb.term(Terminator::Br(tgt(jb, &[none])));
        self.start_block(jb);
        res
    }

    /// `""` or `null`, as an owned value.
    fn empty_pull(&mut self, nullable: bool) -> ValueId {
        if nullable {
            return self.fb.emit1(Op::Null, It::Opt(Box::new(It::Str)));
        }
        let s = self.str_const("");
        self.retain(s);
        s
    }
}
