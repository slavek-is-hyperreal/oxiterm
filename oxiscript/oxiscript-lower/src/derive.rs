//! Compiler-derived `equals` and `hash` functions for `struct` and `union`
//! types that declare `implements Eq` / `Hash` / `HashEq<T>` (D-57).

use crate::ctx::Lw;
use crate::fb::{tgt, Fb};
use crate::types::mangle;
use oxiscript_check::{DefId, DefKind, ParamId, Ty, TyKind};
use oxiscript_ir::{BinOp as IrBinOp, CmpOp, Const, FieldRef, Op, Ovf, Terminator, TrapKind, Ty as It, ValueId};
use oxiscript_syntax::NumTy;

impl<'c, 'a> Lw<'c, 'a> {
    /// Normalize any union variant / narrowed subset type to its owning union `Adt(u, args)`.
    pub fn canonical_eq_ty(&mut self, t: Ty) -> Ty {
        match self.ck.tys.kind(t).clone() {
            TyKind::Variants(u, args, _) => self.ck.tys.adt(u, &args),
            TyKind::Adt(d, args) => match self.kind_of(d) {
                DefKind::Variant { union: Some(u), index } => {
                    let uargs = self.variant_union_args(u, index, &args);
                    self.ck.tys.adt(u, &uargs)
                }
                _ => t,
            },
            _ => t,
        }
    }

    /// Ensure the derived `equals(a, b) -> bool` function for `ty` exists; returns its IR symbol.
    pub fn ensure_derived_eq(&mut self, ty: Ty) -> String {
        let ty = self.canonical_eq_ty(ty);
        let ir_ty = self.repr(ty).unwrap_or(It::I32);
        let sym = format!("lw.eq.{}", mangle(&ir_ty));
        if !self.helper_done.insert(sym.clone()) {
            return sym;
        }
        let mut fb = Fb::new(&sym);
        let a = fb.param("a", ir_ty.clone(), false);
        let b = fb.param("b", ir_ty.clone(), false);
        fb.f.rets = vec![It::Bool];
        let false_blk = fb.new_block("eq_false");

        match self.ck.tys.kind(ty).clone() {
            TyKind::Adt(d, args) if self.kind_of(d) == DefKind::Struct => {
                let map = self.tparam_map(d, &args);
                let fields = self
                    .ck
                    .records
                    .get(&d)
                    .map(|r| r.fields.clone())
                    .unwrap_or_default();
                let ir_name = match &ir_ty {
                    It::Ref(n) => n.clone(),
                    _ => String::new(),
                };
                for f in fields.iter().filter(|f| !f.is_static) {
                    let fty = self.subst(f.ty, &map);
                    let Some(ft_ir) = self.repr(fty) else { continue };
                    let fa = fb.emit1(
                        Op::GetField {
                            field: FieldRef {
                                ty: ir_name.clone(),
                                variant: None,
                                field: f.name.clone(),
                            },
                            obj: a,
                        },
                        ft_ir.clone(),
                    );
                    let fb_val = fb.emit1(
                        Op::GetField {
                            field: FieldRef {
                                ty: ir_name.clone(),
                                variant: None,
                                field: f.name.clone(),
                            },
                            obj: b,
                        },
                        ft_ir,
                    );
                    self.emit_eq_val(&mut fb, fty, fa, fb_val, false_blk);
                }
                let tval = fb.emit1(Op::Const(Const::Bool(true)), It::Bool);
                fb.term(Terminator::Ret(vec![tval]));
            }
            TyKind::Adt(u, args) if self.kind_of(u) == DefKind::Union => {
                let ir_name = match &ir_ty {
                    It::Ref(n) => n.clone(),
                    _ => String::new(),
                };
                let tag_a = fb.emit1(Op::Tag { obj: a }, It::U32);
                let tag_b = fb.emit1(Op::Tag { obj: b }, It::U32);
                let same_tag = fb.emit1(Op::Cmp { op: CmpOp::Eq, a: tag_a, b: tag_b }, It::Bool);
                let dispatch = fb.new_block("eq_dispatch");
                fb.term(Terminator::BrIf {
                    cond: same_tag,
                    then: tgt(dispatch, &[]),
                    els: tgt(false_blk, &[]),
                });
                let sig = self.ck.unions.get(&u).cloned();
                let umap = self.tparam_map(u, &args);
                let vnames = self.union_variants.get(&ir_name).cloned().unwrap_or_default();
                let trap_blk = fb.new_block("eq_trap");
                fb.cur = trap_blk;
                fb.term(Terminator::Trap(TrapKind::Unreachable));
                let mut cases = Vec::new();
                let mut vblks = Vec::new();
                if let Some(sig) = &sig {
                    for (i, _) in sig.variants.iter().enumerate() {
                        let vb = fb.new_block(&format!("eq_v{i}"));
                        cases.push((i as i64, tgt(vb, &[])));
                        vblks.push(vb);
                    }
                }
                fb.cur = dispatch;
                fb.term(Terminator::Switch {
                    value: tag_a,
                    cases,
                    default: tgt(trap_blk, &[]),
                });
                if let Some(sig) = sig {
                    for (i, v) in sig.variants.iter().enumerate() {
                        fb.cur = vblks[i];
                        let vname = vnames.get(i).cloned().unwrap_or_else(|| format!("v{i}"));
                        let vtps = self.ck.defs[v.def.0 as usize].tparams.clone();
                        let vargs: Vec<Ty> = v.args.iter().map(|x| self.subst(*x, &umap)).collect();
                        let vmap: Vec<(ParamId, Ty)> = vtps.into_iter().zip(vargs).collect();
                        let fields = self
                            .ck
                            .records
                            .get(&v.def)
                            .map(|r| r.fields.clone())
                            .unwrap_or_default();
                        for f in fields.iter().filter(|f| !f.is_static) {
                            let fty = self.subst(f.ty, &vmap);
                            let Some(ft_ir) = self.repr(fty) else { continue };
                            let fa = fb.emit1(
                                Op::GetField {
                                    field: FieldRef {
                                        ty: ir_name.clone(),
                                        variant: Some(vname.clone()),
                                        field: f.name.clone(),
                                    },
                                    obj: a,
                                },
                                ft_ir.clone(),
                            );
                            let fb_val = fb.emit1(
                                Op::GetField {
                                    field: FieldRef {
                                        ty: ir_name.clone(),
                                        variant: Some(vname.clone()),
                                        field: f.name.clone(),
                                    },
                                    obj: b,
                                },
                                ft_ir,
                            );
                            self.emit_eq_val(&mut fb, fty, fa, fb_val, false_blk);
                        }
                        let tval = fb.emit1(Op::Const(Const::Bool(true)), It::Bool);
                        fb.term(Terminator::Ret(vec![tval]));
                    }
                }
            }
            _ => {
                let fval = fb.emit1(Op::Const(Const::Bool(false)), It::Bool);
                fb.term(Terminator::Ret(vec![fval]));
            }
        }

        fb.cur = false_blk;
        let fval = fb.emit1(Op::Const(Const::Bool(false)), It::Bool);
        fb.term(Terminator::Ret(vec![fval]));
        self.out.funcs.push(fb.finish());
        sym
    }

    /// Compare two loaded values. A managed load (field or element, not owned by this helper) is
    /// retained for the comparison when it is anything but a string: the comparison can run a user
    /// `equals` that drops the container the value came from (BA-W-02b), so every exit (equal or not)
    /// releases it again.
    fn emit_eq_val(&mut self, fb: &mut Fb, ty: Ty, av: ValueId, bv: ValueId, false_blk: oxiscript_ir::BlockId) {
        if !fb.is_managed(av) || !self.may_run_user(ty, "equals", &mut Vec::new()) {
            return self.emit_eq_val_raw(fb, ty, av, bv, false_blk);
        }
        fb.emit0(Op::Retain { val: av });
        fb.emit0(Op::Retain { val: bv });
        let rel_false = fb.new_block("eq_rel_false");
        self.emit_eq_val_raw(fb, ty, av, bv, rel_false);
        fb.emit0(Op::Release { val: av });
        fb.emit0(Op::Release { val: bv });
        let cont = fb.cur;
        fb.cur = rel_false;
        fb.emit0(Op::Release { val: av });
        fb.emit0(Op::Release { val: bv });
        fb.term(Terminator::Br(tgt(false_blk, &[])));
        fb.cur = cont;
    }

    fn emit_eq_val_raw(&mut self, fb: &mut Fb, ty: Ty, av: ValueId, bv: ValueId, false_blk: oxiscript_ir::BlockId) {
        match self.ck.tys.kind(ty).clone() {
            TyKind::Num(_) | TyKind::Bool => {
                let eq = fb.emit1(Op::Cmp { op: CmpOp::Eq, a: av, b: bv }, It::Bool);
                let next = fb.new_block("eq_next");
                fb.term(Terminator::BrIf {
                    cond: eq,
                    then: tgt(next, &[]),
                    els: tgt(false_blk, &[]),
                });
                fb.cur = next;
            }
            TyKind::Str => {
                let eq = fb.emit1(Op::StrEq { a: av, b: bv }, It::Bool);
                let next = fb.new_block("eq_next");
                fb.term(Terminator::BrIf {
                    cond: eq,
                    then: tgt(next, &[]),
                    els: tgt(false_blk, &[]),
                });
                fb.cur = next;
            }
            TyKind::Nullable(inner) => {
                let an = fb.emit1(Op::IsNull { val: av }, It::Bool);
                let bn = fb.emit1(Op::IsNull { val: bv }, It::Bool);
                let a_null = fb.new_block("eq_an");
                let a_some = fb.new_block("eq_as");
                let both_some = fb.new_block("eq_bs");
                let done = fb.new_block("eq_ndone");
                fb.term(Terminator::BrIf {
                    cond: an,
                    then: tgt(a_null, &[]),
                    els: tgt(a_some, &[]),
                });
                fb.cur = a_null;
                fb.term(Terminator::BrIf {
                    cond: bn,
                    then: tgt(done, &[]),
                    els: tgt(false_blk, &[]),
                });
                fb.cur = a_some;
                fb.term(Terminator::BrIf {
                    cond: bn,
                    then: tgt(false_blk, &[]),
                    els: tgt(both_some, &[]),
                });
                fb.cur = both_some;
                let ua = self.emit_unopt(fb, av, inner);
                let ub = self.emit_unopt(fb, bv, inner);
                self.emit_eq_val(fb, inner, ua, ub, false_blk);
                fb.term(Terminator::Br(tgt(done, &[])));
                fb.cur = done;
            }
            TyKind::Array(elem) => {
                let la = fb.emit1(Op::ArrayLen { arr: av }, It::I32);
                let lb = fb.emit1(Op::ArrayLen { arr: bv }, It::I32);
                let len_eq = fb.emit1(Op::Cmp { op: CmpOp::Eq, a: la, b: lb }, It::Bool);
                let loop_blk = fb.new_block("aeq_loop");
                let body_blk = fb.new_block("aeq_body");
                let done_blk = fb.new_block("aeq_done");
                let i_init = fb.emit1(Op::Const(Const::Int(0)), It::I32);
                fb.term(Terminator::BrIf {
                    cond: len_eq,
                    then: tgt(loop_blk, &[i_init]),
                    els: tgt(false_blk, &[]),
                });
                let i_param = fb.block_param(loop_blk, "i", It::I32);
                fb.cur = loop_blk;
                let cond = fb.emit1(Op::Cmp { op: CmpOp::Lt, a: i_param, b: la }, It::Bool);
                fb.term(Terminator::BrIf {
                    cond,
                    then: tgt(body_blk, &[]),
                    els: tgt(done_blk, &[]),
                });
                fb.cur = body_blk;
                let elem_ir = self.repr(elem).unwrap_or(It::I32);
                let ea = fb.emit1(Op::ArrayGet { arr: av, idx: i_param }, elem_ir.clone());
                let eb = fb.emit1(Op::ArrayGet { arr: bv, idx: i_param }, elem_ir);
                self.emit_eq_val(fb, elem, ea, eb, false_blk);
                let one = fb.emit1(Op::Const(Const::Int(1)), It::I32);
                let i_next = fb.emit1(Op::Bin { op: IrBinOp::Add, ovf: Ovf::Wrap, a: i_param, b: one }, It::I32);
                fb.term(Terminator::Br(tgt(loop_blk, &[i_next])));
                fb.cur = done_blk;
            }
            TyKind::Variants(..) => {
                let callee = self.ensure_derived_eq(ty);
                let eq = fb.emit1(Op::Call { callee, args: vec![av, bv] }, It::Bool);
                let next = fb.new_block("eq_next");
                fb.term(Terminator::BrIf {
                    cond: eq,
                    then: tgt(next, &[]),
                    els: tgt(false_blk, &[]),
                });
                fb.cur = next;
            }
            TyKind::Adt(d, args) => match self.kind_of(d) {
                DefKind::Enum => {
                    let eq = fb.emit1(Op::Cmp { op: CmpOp::Eq, a: av, b: bv }, It::Bool);
                    let next = fb.new_block("eq_next");
                    fb.term(Terminator::BrIf {
                        cond: eq,
                        then: tgt(next, &[]),
                        els: tgt(false_blk, &[]),
                    });
                    fb.cur = next;
                }
                DefKind::Struct => {
                    let callee = if let Some(md) = self.user_method(d, "equals") {
                        self.fn_sym(md, args.to_vec())
                    } else {
                        self.ensure_derived_eq(ty)
                    };
                    let eq = fb.emit1(Op::Call { callee, args: vec![av, bv] }, It::Bool);
                    let next = fb.new_block("eq_next");
                    fb.term(Terminator::BrIf {
                        cond: eq,
                        then: tgt(next, &[]),
                        els: tgt(false_blk, &[]),
                    });
                    fb.cur = next;
                }
                DefKind::Union | DefKind::Variant { .. } => {
                    let callee = self.ensure_derived_eq(ty);
                    let eq = fb.emit1(Op::Call { callee, args: vec![av, bv] }, It::Bool);
                    let next = fb.new_block("eq_next");
                    fb.term(Terminator::BrIf {
                        cond: eq,
                        then: tgt(next, &[]),
                        els: tgt(false_blk, &[]),
                    });
                    fb.cur = next;
                }
                DefKind::Class => {
                    let eq = if let Some(md) = self.user_method(d, "equals") {
                        let callee = self.fn_sym(md, args.to_vec());
                        fb.emit1(Op::Call { callee, args: vec![av, bv] }, It::Bool)
                    } else {
                        fb.emit1(Op::Cmp { op: CmpOp::Eq, a: av, b: bv }, It::Bool)
                    };
                    let next = fb.new_block("eq_next");
                    fb.term(Terminator::BrIf {
                        cond: eq,
                        then: tgt(next, &[]),
                        els: tgt(false_blk, &[]),
                    });
                    fb.cur = next;
                }
                _ => {
                    fb.term(Terminator::Br(tgt(false_blk, &[])));
                    fb.cur = fb.new_block("eq_dead");
                }
            },
            _ => {
                fb.term(Terminator::Br(tgt(false_blk, &[])));
                fb.cur = fb.new_block("eq_dead");
            }
        }
    }

    /// Ensure the derived `hash(a) -> u64` function for `ty` exists; returns its IR symbol.
    pub fn ensure_derived_hash(&mut self, ty: Ty) -> String {
        let ty = self.canonical_eq_ty(ty);
        let ir_ty = self.repr(ty).unwrap_or(It::I32);
        let sym = format!("lw.hash.{}", mangle(&ir_ty));
        if !self.helper_done.insert(sym.clone()) {
            return sym;
        }
        let h_u64 = self.helper("hash_u64");
        let h_comb = self.helper("hash_combine");
        let mut fb = Fb::new(&sym);
        let a = fb.param("a", ir_ty.clone(), false);
        fb.f.rets = vec![It::U64];

        match self.ck.tys.kind(ty).clone() {
            TyKind::Adt(d, args) if self.kind_of(d) == DefKind::Struct => {
                let map = self.tparam_map(d, &args);
                let fields = self
                    .ck
                    .records
                    .get(&d)
                    .map(|r| r.fields.clone())
                    .unwrap_or_default();
                let ir_name = match &ir_ty {
                    It::Ref(n) => n.clone(),
                    _ => String::new(),
                };
                let zero = fb.emit1(Op::Const(Const::Int(0)), It::U64);
                let mut acc = fb.emit1(Op::Call { callee: h_u64.clone(), args: vec![zero] }, It::U64);
                for f in fields.iter().filter(|f| !f.is_static) {
                    let fty = self.subst(f.ty, &map);
                    let Some(ft_ir) = self.repr(fty) else { continue };
                    let fv = fb.emit1(
                        Op::GetField {
                            field: FieldRef {
                                ty: ir_name.clone(),
                                variant: None,
                                field: f.name.clone(),
                            },
                            obj: a,
                        },
                        ft_ir,
                    );
                    let fh = self.emit_hash_val(&mut fb, fty, fv);
                    acc = fb.emit1(Op::Call { callee: h_comb.clone(), args: vec![acc, fh] }, It::U64);
                }
                fb.term(Terminator::Ret(vec![acc]));
            }
            TyKind::Adt(u, args) if self.kind_of(u) == DefKind::Union => {
                let ir_name = match &ir_ty {
                    It::Ref(n) => n.clone(),
                    _ => String::new(),
                };
                let tag = fb.emit1(Op::Tag { obj: a }, It::U32);
                let tag64 = fb.emit1(Op::Conv { ovf: Ovf::Wrap, a: tag }, It::U64);
                let tag_h = fb.emit1(Op::Call { callee: h_u64, args: vec![tag64] }, It::U64);
                let sig = self.ck.unions.get(&u).cloned();
                let umap = self.tparam_map(u, &args);
                let vnames = self.union_variants.get(&ir_name).cloned().unwrap_or_default();
                let trap_blk = fb.new_block("h_trap");
                let entry_blk = fb.cur;
                fb.cur = trap_blk;
                fb.term(Terminator::Trap(TrapKind::Unreachable));
                let mut cases = Vec::new();
                let mut vblks = Vec::new();
                if let Some(sig) = &sig {
                    for (i, _) in sig.variants.iter().enumerate() {
                        let vb = fb.new_block(&format!("h_v{i}"));
                        cases.push((i as i64, tgt(vb, &[])));
                        vblks.push(vb);
                    }
                }
                fb.cur = entry_blk;
                fb.term(Terminator::Switch {
                    value: tag,
                    cases,
                    default: tgt(trap_blk, &[]),
                });
                if let Some(sig) = sig {
                    for (i, v) in sig.variants.iter().enumerate() {
                        fb.cur = vblks[i];
                        let vname = vnames.get(i).cloned().unwrap_or_else(|| format!("v{i}"));
                        let vtps = self.ck.defs[v.def.0 as usize].tparams.clone();
                        let vargs: Vec<Ty> = v.args.iter().map(|x| self.subst(*x, &umap)).collect();
                        let vmap: Vec<(ParamId, Ty)> = vtps.into_iter().zip(vargs).collect();
                        let fields = self
                            .ck
                            .records
                            .get(&v.def)
                            .map(|r| r.fields.clone())
                            .unwrap_or_default();
                        let mut acc = tag_h;
                        for f in fields.iter().filter(|f| !f.is_static) {
                            let fty = self.subst(f.ty, &vmap);
                            let Some(ft_ir) = self.repr(fty) else { continue };
                            let fv = fb.emit1(
                                Op::GetField {
                                    field: FieldRef {
                                        ty: ir_name.clone(),
                                        variant: Some(vname.clone()),
                                        field: f.name.clone(),
                                    },
                                    obj: a,
                                },
                                ft_ir,
                            );
                            let fh = self.emit_hash_val(&mut fb, fty, fv);
                            acc = fb.emit1(Op::Call { callee: h_comb.clone(), args: vec![acc, fh] }, It::U64);
                        }
                        fb.term(Terminator::Ret(vec![acc]));
                    }
                }
            }
            _ => {
                let z = fb.emit1(Op::Const(Const::Int(0)), It::U64);
                fb.term(Terminator::Ret(vec![z]));
            }
        }
        self.out.funcs.push(fb.finish());
        sym
    }

    /// Hash a loaded value; a managed non-string load is retained around it, since hashing can run a
    /// user `hash` that drops the container the value came from (BA-W-02b).
    fn emit_hash_val(&mut self, fb: &mut Fb, ty: Ty, av: ValueId) -> ValueId {
        if !fb.is_managed(av) || !self.may_run_user(ty, "hash", &mut Vec::new()) {
            return self.emit_hash_val_raw(fb, ty, av);
        }
        fb.emit0(Op::Retain { val: av });
        let h = self.emit_hash_val_raw(fb, ty, av);
        fb.emit0(Op::Release { val: av });
        h
    }

    fn emit_hash_val_raw(&mut self, fb: &mut Fb, ty: Ty, av: ValueId) -> ValueId {
        let h_u64 = self.helper("hash_u64");
        let h_comb = self.helper("hash_combine");
        match self.ck.tys.kind(ty).clone() {
            TyKind::Num(NumTy::F64) => {
                let pz = fb.emit1(Op::Const(Const::F64(0.0f64.to_bits())), It::F64);
                let norm = fb.emit1(Op::Bin { op: IrBinOp::Add, ovf: Ovf::Trap, a: av, b: pz }, It::F64);
                let u = fb.emit1(Op::Bitcast { a: norm }, It::U64);
                fb.emit1(Op::Call { callee: h_u64, args: vec![u] }, It::U64)
            }
            TyKind::Num(NumTy::F32) => {
                let pz = fb.emit1(Op::Const(Const::F32(0.0f32.to_bits())), It::F32);
                let norm = fb.emit1(Op::Bin { op: IrBinOp::Add, ovf: Ovf::Trap, a: av, b: pz }, It::F32);
                let bits = fb.emit1(Op::Bitcast { a: norm }, It::U32);
                let u = fb.emit1(Op::Conv { ovf: Ovf::Wrap, a: bits }, It::U64);
                fb.emit1(Op::Call { callee: h_u64, args: vec![u] }, It::U64)
            }
            TyKind::Num(_) => {
                let u = if *fb.ty(av) == It::U64 {
                    av
                } else {
                    fb.emit1(Op::Conv { ovf: Ovf::Wrap, a: av }, It::U64)
                };
                fb.emit1(Op::Call { callee: h_u64, args: vec![u] }, It::U64)
            }
            TyKind::Bool => {
                let one = fb.emit1(Op::Const(Const::Int(1)), It::U64);
                let zero = fb.emit1(Op::Const(Const::Int(0)), It::U64);
                let u = fb.emit1(Op::Select { cond: av, a: one, b: zero }, It::U64);
                fb.emit1(Op::Call { callee: h_u64, args: vec![u] }, It::U64)
            }
            TyKind::Str => {
                let h_str = self.helper("hash_str");
                fb.emit1(Op::Call { callee: h_str, args: vec![av] }, It::U64)
            }
            TyKind::Nullable(inner) => {
                let isn = fb.emit1(Op::IsNull { val: av }, It::Bool);
                let null_blk = fb.new_block("hn_null");
                let some_blk = fb.new_block("hn_some");
                let done_blk = fb.new_block("hn_done");
                let out = fb.block_param(done_blk, "h", It::U64);
                fb.term(Terminator::BrIf {
                    cond: isn,
                    then: tgt(null_blk, &[]),
                    els: tgt(some_blk, &[]),
                });
                fb.cur = null_blk;
                let zero = fb.emit1(Op::Const(Const::Int(0)), It::U64);
                let nh = fb.emit1(Op::Call { callee: h_u64, args: vec![zero] }, It::U64);
                fb.term(Terminator::Br(tgt(done_blk, &[nh])));
                fb.cur = some_blk;
                let uv = self.emit_unopt(fb, av, inner);
                let ih = self.emit_hash_val(fb, inner, uv);
                let one = fb.emit1(Op::Const(Const::Int(1)), It::U64);
                let sh = fb.emit1(Op::Call { callee: h_comb, args: vec![one, ih] }, It::U64);
                fb.term(Terminator::Br(tgt(done_blk, &[sh])));
                fb.cur = done_blk;
                out
            }
            TyKind::Array(elem) => {
                let len = fb.emit1(Op::ArrayLen { arr: av }, It::I32);
                let len64 = fb.emit1(Op::Conv { ovf: Ovf::Wrap, a: len }, It::U64);
                let init_acc = fb.emit1(Op::Call { callee: h_u64, args: vec![len64] }, It::U64);
                let i_init = fb.emit1(Op::Const(Const::Int(0)), It::I32);
                let loop_blk = fb.new_block("ah_loop");
                let body_blk = fb.new_block("ah_body");
                let done_blk = fb.new_block("ah_done");
                fb.term(Terminator::Br(tgt(loop_blk, &[i_init, init_acc])));
                let i_param = fb.block_param(loop_blk, "i", It::I32);
                let acc_param = fb.block_param(loop_blk, "acc", It::U64);
                let out = fb.block_param(done_blk, "h", It::U64);
                fb.cur = loop_blk;
                let cond = fb.emit1(Op::Cmp { op: CmpOp::Lt, a: i_param, b: len }, It::Bool);
                fb.term(Terminator::BrIf {
                    cond,
                    then: tgt(body_blk, &[]),
                    els: tgt(done_blk, &[acc_param]),
                });
                fb.cur = body_blk;
                let elem_ir = self.repr(elem).unwrap_or(It::I32);
                let el = fb.emit1(Op::ArrayGet { arr: av, idx: i_param }, elem_ir);
                let eh = self.emit_hash_val(fb, elem, el);
                let acc_next = fb.emit1(Op::Call { callee: h_comb, args: vec![acc_param, eh] }, It::U64);
                let one = fb.emit1(Op::Const(Const::Int(1)), It::I32);
                let i_next = fb.emit1(Op::Bin { op: IrBinOp::Add, ovf: Ovf::Wrap, a: i_param, b: one }, It::I32);
                fb.term(Terminator::Br(tgt(loop_blk, &[i_next, acc_next])));
                fb.cur = done_blk;
                out
            }
            TyKind::Variants(..) => {
                let callee = self.ensure_derived_hash(ty);
                fb.emit1(Op::Call { callee, args: vec![av] }, It::U64)
            }
            TyKind::Adt(d, args) => match self.kind_of(d) {
                DefKind::Enum => {
                    let u = fb.emit1(Op::Conv { ovf: Ovf::Wrap, a: av }, It::U64);
                    fb.emit1(Op::Call { callee: h_u64, args: vec![u] }, It::U64)
                }
                DefKind::Struct => {
                    let callee = if let Some(md) = self.user_method(d, "hash") {
                        self.fn_sym(md, args.to_vec())
                    } else {
                        self.ensure_derived_hash(ty)
                    };
                    fb.emit1(Op::Call { callee, args: vec![av] }, It::U64)
                }
                DefKind::Union | DefKind::Variant { .. } => {
                    let callee = self.ensure_derived_hash(ty);
                    fb.emit1(Op::Call { callee, args: vec![av] }, It::U64)
                }
                DefKind::Class => {
                    if let Some(md) = self.user_method(d, "hash") {
                        let callee = self.fn_sym(md, args.to_vec());
                        fb.emit1(Op::Call { callee, args: vec![av] }, It::U64)
                    } else {
                        fb.emit1(Op::Const(Const::Int(0)), It::U64)
                    }
                }
                _ => fb.emit1(Op::Const(Const::Int(0)), It::U64),
            },
            _ => fb.emit1(Op::Const(Const::Int(0)), It::U64),
        }
    }

    fn emit_unopt(&mut self, fb: &mut Fb, v: ValueId, inner: Ty) -> ValueId {
        let inner_ir = self.repr(inner).unwrap_or(It::I32);
        if inner_ir.is_scalar() {
            let nb = self.box_type(&inner_ir);
            let b = fb.emit1(Op::Unopt { val: v }, It::Ref(nb.clone()));
            fb.emit1(
                Op::GetField {
                    field: FieldRef {
                        ty: nb,
                        variant: None,
                        field: "v".into(),
                    },
                    obj: b,
                },
                inner_ir,
            )
        } else {
            fb.emit1(Op::Unopt { val: v }, inner_ir)
        }
    }

    /// Can comparing (`method` = `"equals"`) or hashing (`"hash"`) a value of `ty` with the derived helpers run a
    /// user-defined `equals`/`hash`? Only then can the comparison drop the container a loaded value came from, so
    /// only then are loads retained (BA-W-02b; a derived compare of plain data stays free of retain/release, which
    /// would also feed the cycle collector's candidate buffer). Unknown shapes answer `true`.
    fn may_run_user(&mut self, ty: Ty, method: &str, seen: &mut Vec<Ty>) -> bool {
        if seen.contains(&ty) {
            return false;
        }
        seen.push(ty);
        match self.ck.tys.kind(ty).clone() {
            TyKind::Num(_) | TyKind::Bool | TyKind::Str => false,
            TyKind::Nullable(inner) | TyKind::Array(inner) => self.may_run_user(inner, method, seen),
            TyKind::Variants(u, args, _) => {
                let t = self.ck.tys.adt(u, &args);
                self.may_run_user(t, method, seen)
            }
            TyKind::Adt(d, args) => match self.kind_of(d) {
                DefKind::Enum => false,
                DefKind::Class => self.user_method(d, method).is_some(),
                DefKind::Struct => {
                    if self.user_method(d, method).is_some() {
                        return true;
                    }
                    let map = self.tparam_map(d, &args);
                    let fields = self.ck.records.get(&d).map(|r| r.fields.clone()).unwrap_or_default();
                    fields.iter().filter(|f| !f.is_static).any(|f| {
                        let fty = self.subst(f.ty, &map);
                        self.may_run_user(fty, method, seen)
                    })
                }
                DefKind::Union => {
                    let Some(sig) = self.ck.unions.get(&d).cloned() else { return true };
                    let umap = self.tparam_map(d, &args);
                    sig.variants.iter().any(|v| {
                        let vtps = self.ck.defs[v.def.0 as usize].tparams.clone();
                        let vargs: Vec<Ty> = v.args.iter().map(|x| self.subst(*x, &umap)).collect();
                        let vmap: Vec<(ParamId, Ty)> = vtps.into_iter().zip(vargs).collect();
                        let fields = self.ck.records.get(&v.def).map(|r| r.fields.clone()).unwrap_or_default();
                        fields.iter().filter(|f| !f.is_static).any(|f| {
                            let fty = self.subst(f.ty, &vmap);
                            self.may_run_user(fty, method, seen)
                        })
                    })
                }
                DefKind::Variant { .. } => {
                    let t = self.canonical_eq_ty(ty);
                    t == ty || self.may_run_user(t, method, seen)
                }
                _ => true,
            },
            _ => true,
        }
    }

    pub fn user_method(&self, d: DefId, name: &str) -> Option<DefId> {
        self.ck
            .records
            .get(&d)
            .and_then(|r| r.methods.iter().find(|(n, _)| n == name).map(|(_, md)| *md))
    }
}
