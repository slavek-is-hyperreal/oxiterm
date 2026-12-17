//! A tiny builder for producing IR programmatically (what slice 8.L's lowering
//! and test generators use). It assigns [`ValueId`]s in call order, so to get
//! canonical numbering (and `parse(print(f)) == f`) call it in textual order:
//! parameters first; then per block, block parameters before instructions.

use crate::types::*;

pub struct FuncBuilder {
    f: Func,
}

impl FuncBuilder {
    pub fn new(name: &str) -> FuncBuilder {
        FuncBuilder {
            f: Func {
                name: name.into(),
                export: false,
                attrs: vec![],
                params: vec![],
                rets: vec![],
                values: vec![],
                blocks: vec![],
            },
        }
    }

    #[must_use]
    pub fn export(mut self) -> Self {
        self.f.export = true;
        self
    }

    #[must_use]
    pub fn rets(mut self, rets: Vec<Ty>) -> Self {
        self.f.rets = rets;
        self
    }

    #[must_use]
    pub fn attr(mut self, name: &str, args: &[&str]) -> Self {
        self.f.attrs.push(Attr {
            name: name.into(),
            args: args.iter().map(ToString::to_string).collect(),
        });
        self
    }

    fn new_value(&mut self, name: &str, ty: Ty) -> ValueId {
        let id = ValueId(self.f.values.len() as u32);
        self.f.values.push(ValueInfo {
            name: name.into(),
            ty,
        });
        id
    }

    pub fn param(&mut self, name: &str, ty: Ty, own: bool) -> ValueId {
        let value = self.new_value(name, ty);
        self.f.params.push(Param { value, own });
        value
    }

    /// Add a block (terminator is a placeholder `trap unreachable` until [`Self::terminate`]).
    pub fn block(&mut self, label: &str) -> BlockId {
        self.f.blocks.push(Block {
            label: label.into(),
            params: vec![],
            borrowed: vec![],
            insts: vec![],
            term: Terminator::Trap(TrapKind::Unreachable),
            term_loc: None,
        });
        BlockId(self.f.blocks.len() as u32 - 1)
    }

    pub fn block_param(&mut self, b: BlockId, name: &str, ty: Ty) -> ValueId {
        let v = self.new_value(name, ty);
        let blk = &mut self.f.blocks[b.0 as usize];
        blk.params.push(v);
        blk.borrowed.push(false);
        v
    }

    /// Add a borrowed block parameter (`borrow`, cursor).
    pub fn block_param_borrowed(&mut self, b: BlockId, name: &str, ty: Ty) -> ValueId {
        let v = self.new_value(name, ty);
        let blk = &mut self.f.blocks[b.0 as usize];
        blk.params.push(v);
        blk.borrowed.push(true);
        v
    }

    /// Append an instruction defining `results` (name, type) pairs.
    pub fn inst(&mut self, b: BlockId, op: Op, results: &[(&str, Ty)]) -> Vec<ValueId> {
        let ids: Vec<ValueId> = results
            .iter()
            .map(|(n, t)| self.new_value(n, t.clone()))
            .collect();
        self.f.blocks[b.0 as usize].insts.push(Inst {
            results: ids.clone(),
            op,
            loc: None,
        });
        ids
    }

    /// Single-result convenience.
    pub fn inst1(&mut self, b: BlockId, op: Op, name: &str, ty: Ty) -> ValueId {
        self.inst(b, op, &[(name, ty)])[0]
    }

    pub fn terminate(&mut self, b: BlockId, term: Terminator) {
        self.f.blocks[b.0 as usize].term = term;
    }

    pub fn finish(self) -> Func {
        self.f
    }
}

/// Branch target helper.
pub fn target(block: BlockId, args: &[ValueId]) -> Target {
    Target {
        block,
        args: args.to_vec(),
    }
}

/// Renumber a function's values into canonical textual order (parameters,
/// then per block its parameters and instruction results) and rewrite every
/// operand. **Verification requires canonical numbering**, so any pass that
/// inserts, removes or reorders value definitions or blocks must call this
/// afterwards. Value *names* are kept.
pub fn renumber(f: &mut Func) {
    let mut map = vec![ValueId(0); f.values.len()];
    let mut vals = Vec::with_capacity(f.values.len());
    let mut take = |old: ValueId, vals: &mut Vec<ValueInfo>, values: &[ValueInfo]| {
        map[old.0 as usize] = ValueId(vals.len() as u32);
        vals.push(values[old.0 as usize].clone());
    };
    let old_values = f.values.clone();
    for p in &f.params {
        take(p.value, &mut vals, &old_values);
    }
    for b in &f.blocks {
        for p in &b.params {
            take(*p, &mut vals, &old_values);
        }
        for i in &b.insts {
            for r in &i.results {
                take(*r, &mut vals, &old_values);
            }
        }
    }
    let m = |v: &mut ValueId| *v = map[v.0 as usize];
    for p in &mut f.params {
        m(&mut p.value);
    }
    for b in &mut f.blocks {
        b.params.iter_mut().for_each(m);
        for i in &mut b.insts {
            i.results.iter_mut().for_each(m);
            for o in i.op.operands_mut() {
                m(o);
            }
            // fact operands are not run-time operands (spec 6.1) but name values all the same (S5)
            for o in i.op.fact_operands_mut() {
                m(o);
            }
        }
        for o in b.term.operands_mut() {
            m(o);
        }
    }
    f.values = vals;
    // the facts inside the value types name values too; rewritten after the table is complete
    for v in &mut f.values {
        for o in v.ty.fact_operands_mut() {
            m(o);
        }
    }
}

// ---- the function builder of the lowering (moved here in 8.IR2 S6: `split_async` builds `__cancel` bodies with it)

use crate::types::Ty as It;

/// A minimal IR function builder: values and blocks are created in any order (`renumber` makes the numbering
/// canonical at the end), instructions carry a source location, and the current insertion block is part of the state.
pub struct Fb {
    pub f: Func,
    pub cur: BlockId,
    pub loc: Option<Loc>,
}

impl Fb {
    pub fn new(name: &str) -> Fb {
        let mut fb = Fb {
            f: Func {
                name: name.to_string(),
                export: false,
                attrs: Vec::new(),
                params: Vec::new(),
                rets: Vec::new(),
                values: Vec::new(),
                blocks: Vec::new(),
            },
            cur: BlockId(0),
            loc: None,
        };
        fb.cur = fb.new_block("entry");
        fb
    }

    fn value(&mut self, hint: &str, ty: It) -> ValueId {
        let id = ValueId(self.f.values.len() as u32);
        self.f.values.push(ValueInfo {
            name: format!("{hint}{}", id.0),
            ty,
        });
        id
    }

    pub fn param(&mut self, hint: &str, ty: It, own: bool) -> ValueId {
        let value = self.value(hint, ty);
        self.f.params.push(Param { value, own });
        value
    }

    pub fn new_block(&mut self, hint: &str) -> BlockId {
        let id = BlockId(self.f.blocks.len() as u32);
        self.f.blocks.push(Block {
            label: format!("{hint}{}", id.0),
            params: Vec::new(),
            borrowed: Vec::new(),
            insts: Vec::new(),
            term: Terminator::Trap(TrapKind::Unreachable),
            term_loc: None,
        });
        id
    }

    pub fn block_param(&mut self, b: BlockId, hint: &str, ty: It) -> ValueId {
        let v = self.value(hint, ty);
        let blk = &mut self.f.blocks[b.0 as usize];
        blk.params.push(v);
        blk.borrowed.push(false);
        v
    }

    pub fn emit(&mut self, op: Op, tys: &[It]) -> Vec<ValueId> {
        let results: Vec<ValueId> = tys.iter().map(|t| self.value("v", t.clone())).collect();
        let loc = self.loc;
        self.f.blocks[self.cur.0 as usize].insts.push(Inst {
            results: results.clone(),
            op,
            loc,
        });
        results
    }

    pub fn emit1(&mut self, op: Op, ty: It) -> ValueId {
        self.emit(op, &[ty])[0]
    }

    pub fn emit0(&mut self, op: Op) {
        self.emit(op, &[]);
    }

    pub fn term(&mut self, t: Terminator) {
        let b = &mut self.f.blocks[self.cur.0 as usize];
        b.term = t;
        b.term_loc = self.loc;
    }

    pub fn ty(&self, v: ValueId) -> &It {
        &self.f.values[v.0 as usize].ty
    }

    pub fn is_managed(&self, v: ValueId) -> bool {
        self.ty(v).is_managed()
    }

    pub fn attr(&mut self, name: &str, args: &[&str]) {
        self.f.attrs.push(Attr {
            name: name.to_string(),
            args: args.iter().map(ToString::to_string).collect(),
        });
    }

    pub fn finish(mut self) -> Func {
        renumber(&mut self.f);
        self.f
    }
}

pub fn tgt(block: BlockId, args: &[ValueId]) -> Target {
    Target {
        block,
        args: args.to_vec(),
    }
}

// ---- small helpers over `Fb` shared by the lowering and `async_split`

/// Type of a frame or cell field that holds a value of IR type `t`: managed references are nullable there
/// (a zeroed object holds null, and a field is cleared by writing null).
pub fn field_ty(t: &It) -> It {
    if t.is_managed() && !matches!(t, It::Opt(_)) {
        It::Opt(Box::new(t.clone()))
    } else {
        t.clone()
    }
}

pub fn getf(fb: &mut Fb, ty: &str, field: &str, obj: ValueId, fty: It) -> ValueId {
    fb.emit1(Op::GetField { field: FieldRef { ty: ty.into(), variant: None, field: field.into() }, obj }, fty)
}

pub fn setf(fb: &mut Fb, ty: &str, field: &str, obj: ValueId, val: ValueId, init: bool) {
    fb.emit0(Op::SetField { field: FieldRef { ty: ty.into(), variant: None, field: field.into() }, obj, val, init });
}

pub fn kint(fb: &mut Fb, t: It, n: i128) -> ValueId {
    fb.emit1(Op::Const(Const::Int(n)), t)
}

/// Read a field that holds a value of type `vty` (borrowed from `obj`): `unopt` after the load when the
/// field is the nullable form of a managed type.
#[allow(clippy::if_not_else)]
pub fn load_field(fb: &mut Fb, ty: &str, field: &str, obj: ValueId, vty: &It) -> ValueId {
    let fty = field_ty(vty);
    let g = getf(fb, ty, field, obj, fty.clone());
    if fty != *vty {
        fb.emit1(Op::Unopt { val: g }, vty.clone())
    } else {
        g
    }
}

pub fn fn_ty(params: Vec<It>, rets: Vec<It>) -> It {
    It::Fn(Box::new(Sig { params, rets }))
}
