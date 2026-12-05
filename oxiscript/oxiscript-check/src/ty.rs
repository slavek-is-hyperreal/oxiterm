//! Interned types. `Ty` is a `Copy` handle; equality is handle equality.

use oxiscript_syntax::NumTy;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Ty(pub u32);

/// A declaration (struct, class, union, variant, enum, interface, alias, host type, function, global, law, namespace).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DefId(pub u32);

/// A generic type parameter (global numbering across the program).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ParamId(pub u32);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TyKind {
    /// Poison type: produced after a diagnostic, assignable to and from everything.
    Error,
    /// The type of expressions that never produce a value (`return`, a call that traps).
    Never,
    Void,
    Bool,
    Num(NumTy),
    Str,
    /// The type of the `null` literal; `T | null` is `Nullable(T)`.
    Null,
    Array(Ty),
    /// `T | null`; `T` is never `Null`, `Nullable`, `Never`, `Void` or `Error`.
    Nullable(Ty),
    /// A nominal type: struct, class, enum, union, union variant, interface,
    /// host capability or host handle, with its type arguments.
    Adt(DefId, Box<[Ty]>),
    /// A subset (at least two, not all) of the variants of a union, as a bit mask
    /// over variant indices. Produced by narrowing only.
    Variants(DefId, Box<[Ty]>, u64),
    Param(ParamId),
    Fn(Box<[Ty]>, Ty),
}

pub const ERROR: Ty = Ty(0);
pub const NEVER: Ty = Ty(1);
pub const VOID: Ty = Ty(2);
pub const BOOL: Ty = Ty(3);
pub const STR: Ty = Ty(4);
pub const NULL: Ty = Ty(5);
const NUM_BASE: u32 = 6;

pub const MAX_TY_DEPTH: u32 = 32;
pub const MAX_TY_COUNT: usize = 400_000;
/// Maximum DAG steps allowed for a single type traversal (substitution, matching, subtyping).
pub const MAX_TY_OP_STEPS: usize = 50_000;
/// Cumulative DAG step budget across all type traversals in a single check run.
pub const MAX_TY_TOTAL_STEPS: usize = 5_000_000;

pub fn num_index(n: NumTy) -> u32 {
    match n {
        NumTy::I8 => 0,
        NumTy::I16 => 1,
        NumTy::I32 => 2,
        NumTy::I64 => 3,
        NumTy::U8 => 4,
        NumTy::U16 => 5,
        NumTy::U32 => 6,
        NumTy::U64 => 7,
        NumTy::F32 => 8,
        NumTy::F64 => 9,
    }
}
pub const ALL_NUM: [NumTy; 10] = [
    NumTy::I8,
    NumTy::I16,
    NumTy::I32,
    NumTy::I64,
    NumTy::U8,
    NumTy::U16,
    NumTy::U32,
    NumTy::U64,
    NumTy::F32,
    NumTy::F64,
];

pub fn num(n: NumTy) -> Ty {
    Ty(NUM_BASE + num_index(n))
}
pub const I32: Ty = Ty(NUM_BASE + 2);
pub const F64: Ty = Ty(NUM_BASE + 9);
pub const U8: Ty = Ty(NUM_BASE + 4);

#[derive(Debug)]
pub struct Interner {
    kinds: Vec<TyKind>,
    depth: Vec<u8>,
    has_error: Vec<bool>,
    has_param: Vec<bool>,
    tree_size: Vec<u64>,
    map: HashMap<TyKind, Ty>,
    /// Cumulative DAG traversal steps charged against [`MAX_TY_TOTAL_STEPS`].
    pub total_steps: usize,
    /// Set when a type was refused for being too deep, the table too big, or a step budget exceeded.
    pub overflowed: bool,
}

impl Default for Interner {
    fn default() -> Self {
        Self::new()
    }
}

impl Interner {
    pub fn new() -> Interner {
        let mut i = Interner {
            kinds: Vec::new(),
            depth: Vec::new(),
            has_error: Vec::new(),
            has_param: Vec::new(),
            tree_size: Vec::new(),
            map: HashMap::new(),
            total_steps: 0,
            overflowed: false,
        };
        for k in [
            TyKind::Error,
            TyKind::Never,
            TyKind::Void,
            TyKind::Bool,
            TyKind::Str,
            TyKind::Null,
        ] {
            i.raw(k);
        }
        for n in ALL_NUM {
            i.raw(TyKind::Num(n));
        }
        i
    }
    fn raw(&mut self, k: TyKind) -> Ty {
        let (d, err, param, size) = match &k {
            TyKind::Error => (0, true, false, 1u64),
            TyKind::Param(_) => (0, false, true, 1u64),
            TyKind::Array(t) | TyKind::Nullable(t) => {
                let i = t.0 as usize;
                (
                    u32::from(self.depth[i]) + 1,
                    self.has_error[i],
                    self.has_param[i],
                    1u64.saturating_add(self.tree_size[i]),
                )
            }
            TyKind::Adt(_, a) | TyKind::Variants(_, a, _) => {
                let d = if a.is_empty() {
                    0
                } else {
                    a.iter()
                        .map(|t| u32::from(self.depth[t.0 as usize]))
                        .max()
                        .unwrap_or(0)
                        + 1
                };
                let err = a.iter().any(|t| self.has_error[t.0 as usize]);
                let param = a.iter().any(|t| self.has_param[t.0 as usize]);
                let size = a
                    .iter()
                    .fold(1u64, |acc, t| acc.saturating_add(self.tree_size[t.0 as usize]));
                (d, err, param, size)
            }
            TyKind::Fn(p, r) => {
                let d = p
                    .iter()
                    .map(|t| u32::from(self.depth[t.0 as usize]))
                    .max()
                    .unwrap_or(0)
                    .max(u32::from(self.depth[r.0 as usize]))
                    + 1;
                let ri = r.0 as usize;
                let err = p.iter().any(|t| self.has_error[t.0 as usize]) || self.has_error[ri];
                let param = p.iter().any(|t| self.has_param[t.0 as usize]) || self.has_param[ri];
                let size = p
                    .iter()
                    .fold(1u64, |acc, t| acc.saturating_add(self.tree_size[t.0 as usize]))
                    .saturating_add(self.tree_size[ri]);
                (d, err, param, size)
            }
            _ => (0, false, false, 1u64),
        };
        let t = Ty(u32::try_from(self.kinds.len()).unwrap_or(u32::MAX));
        self.depth.push(u8::try_from(d.min(255)).unwrap_or(255));
        self.has_error.push(err);
        self.has_param.push(param);
        self.tree_size.push(size);
        self.kinds.push(k.clone());
        self.map.insert(k, t);
        t
    }
    pub fn mk(&mut self, k: TyKind) -> Ty {
        if let Some(&t) = self.map.get(&k) {
            return t;
        }
        if self.kinds.len() >= MAX_TY_COUNT {
            self.overflowed = true;
            return ERROR;
        }
        let t = self.raw(k);
        if u32::from(self.depth[t.0 as usize]) > MAX_TY_DEPTH {
            self.overflowed = true;
            return ERROR;
        }
        t
    }
    pub fn kind(&self, t: Ty) -> &TyKind {
        &self.kinds[t.0 as usize]
    }
    pub fn depth(&self, t: Ty) -> u32 {
        u32::from(self.depth[t.0 as usize])
    }
    pub fn tree_size(&self, t: Ty) -> u64 {
        self.tree_size[t.0 as usize]
    }
    pub fn len(&self) -> usize {
        self.kinds.len()
    }
    pub fn is_empty(&self) -> bool {
        self.kinds.is_empty()
    }
    /// Charge one DAG traversal step against both the per-operation and cumulative budgets.
    pub fn charge_step(&mut self, op_steps: &mut usize) -> bool {
        *op_steps += 1;
        self.total_steps += 1;
        if *op_steps > MAX_TY_OP_STEPS || self.total_steps > MAX_TY_TOTAL_STEPS {
            self.overflowed = true;
            false
        } else {
            true
        }
    }
    pub fn array(&mut self, t: Ty) -> Ty {
        if t == ERROR {
            return ERROR;
        }
        self.mk(TyKind::Array(t))
    }
    /// `t | null`, canonicalised (idempotent; `null | null` is `null`; poison stays poison).
    pub fn nullable(&mut self, t: Ty) -> Ty {
        match self.kind(t) {
            TyKind::Null | TyKind::Nullable(_) | TyKind::Error | TyKind::Never | TyKind::Void => t,
            _ => self.mk(TyKind::Nullable(t)),
        }
    }
    pub fn adt(&mut self, d: DefId, args: &[Ty]) -> Ty {
        if args.contains(&ERROR) {
            return ERROR;
        }
        self.mk(TyKind::Adt(d, args.into()))
    }
    pub fn func(&mut self, p: &[Ty], r: Ty) -> Ty {
        self.mk(TyKind::Fn(p.into(), r))
    }
    /// Replace type parameters. Linear in the DAG size of `t` (memoized by `Ty` handle).
    pub fn subst(&mut self, t: Ty, map: &[(ParamId, Ty)]) -> Ty {
        if map.is_empty() || !self.has_param(t) {
            return t;
        }
        if self.overflowed {
            return ERROR;
        }
        let mut memo: HashMap<Ty, Ty> = HashMap::new();
        let mut steps = 0usize;
        self.subst_dag(t, map, &mut memo, &mut steps)
    }
    fn subst_dag(
        &mut self,
        t: Ty,
        map: &[(ParamId, Ty)],
        memo: &mut HashMap<Ty, Ty>,
        steps: &mut usize,
    ) -> Ty {
        if self.overflowed {
            return ERROR;
        }
        if !self.has_param(t) {
            return t;
        }
        if let Some(&cached) = memo.get(&t) {
            return cached;
        }
        if !self.charge_step(steps) {
            return ERROR;
        }
        let out = match self.kind(t).clone() {
            TyKind::Param(p) => map.iter().find(|(q, _)| *q == p).map_or(t, |(_, r)| *r),
            TyKind::Array(e) => {
                let e2 = self.subst_dag(e, map, memo, steps);
                if e2 == e {
                    t
                } else {
                    self.array(e2)
                }
            }
            TyKind::Nullable(e) => {
                let e2 = self.subst_dag(e, map, memo, steps);
                if e2 == e {
                    t
                } else {
                    self.nullable(e2)
                }
            }
            TyKind::Adt(d, a) => {
                let mut na = Vec::with_capacity(a.len());
                for x in &a {
                    na.push(self.subst_dag(*x, map, memo, steps));
                    if self.overflowed {
                        return ERROR;
                    }
                }
                if *na == *a {
                    t
                } else {
                    self.adt(d, &na)
                }
            }
            TyKind::Variants(d, a, m) => {
                let mut na = Vec::with_capacity(a.len());
                for x in &a {
                    na.push(self.subst_dag(*x, map, memo, steps));
                    if self.overflowed {
                        return ERROR;
                    }
                }
                if *na == *a || na.contains(&ERROR) {
                    t
                } else {
                    self.mk(TyKind::Variants(d, na.into(), m))
                }
            }
            TyKind::Fn(p, r) => {
                let mut np = Vec::with_capacity(p.len());
                for x in &p {
                    np.push(self.subst_dag(*x, map, memo, steps));
                    if self.overflowed {
                        return ERROR;
                    }
                }
                let nr = self.subst_dag(r, map, memo, steps);
                if self.overflowed {
                    return ERROR;
                }
                if *np == *p && nr == r {
                    t
                } else {
                    self.func(&np, nr)
                }
            }
            _ => t,
        };
        memo.insert(t, out);
        out
    }
    pub fn contains_param(&self, t: Ty, p: ParamId) -> bool {
        if !self.has_param(t) {
            return false;
        }
        let mut seen: HashSet<Ty> = HashSet::new();
        let mut stack = vec![t];
        let mut steps = 0usize;
        while let Some(cur) = stack.pop() {
            if !self.has_param(cur) || !seen.insert(cur) {
                continue;
            }
            steps += 1;
            if steps > MAX_TY_OP_STEPS {
                return false;
            }
            match self.kind(cur) {
                TyKind::Param(q) => {
                    if *q == p {
                        return true;
                    }
                }
                TyKind::Array(e) | TyKind::Nullable(e) => stack.push(*e),
                TyKind::Adt(_, a) | TyKind::Variants(_, a, _) => stack.extend(a.iter().copied()),
                TyKind::Fn(ps, r) => {
                    stack.extend(ps.iter().copied());
                    stack.push(*r);
                }
                _ => {}
            }
        }
        false
    }
    pub fn has_param(&self, t: Ty) -> bool {
        self.has_param[t.0 as usize]
    }
    pub fn has_error(&self, t: Ty) -> bool {
        self.has_error[t.0 as usize]
    }
}

pub fn int_bits(n: NumTy) -> u32 {
    match n {
        NumTy::I8 | NumTy::U8 => 8,
        NumTy::I16 | NumTy::U16 => 16,
        NumTy::I32 | NumTy::U32 | NumTy::F32 => 32,
        NumTy::I64 | NumTy::U64 | NumTy::F64 => 64,
    }
}
pub fn is_signed(n: NumTy) -> bool {
    matches!(n, NumTy::I8 | NumTy::I16 | NumTy::I32 | NumTy::I64)
}
pub fn is_int(n: NumTy) -> bool {
    !n.is_float()
}
/// Largest magnitude representable as a non-negative value (`neg == false`) or
/// as a negated value (`neg == true`) in integer type `n`.
pub fn int_max(n: NumTy, neg: bool) -> u128 {
    let bits = int_bits(n);
    if is_signed(n) {
        let h = 1u128 << (bits - 1);
        if neg {
            h
        } else {
            h - 1
        }
    } else if neg {
        0
    } else {
        (1u128 << bits) - 1
    }
}

/// Implicit lossless numeric widening (D-37): is every value of `from` exactly representable in `to`?
/// Applies only at an assignment, a call argument and a `return`, never inside operators.
pub fn widens_losslessly(from: NumTy, to: NumTy) -> bool {
    if from == to {
        return false;
    }
    if from.is_float() {
        return from == NumTy::F32 && to == NumTy::F64;
    }
    let fb = int_bits(from);
    if to.is_float() {
        // f32 has a 24-bit significand, f64 53 bits
        let mant = if to == NumTy::F32 { 24 } else { 53 };
        let need = if is_signed(from) { fb - 1 } else { fb };
        return need <= mant;
    }
    let tb = int_bits(to);
    match (is_signed(from), is_signed(to)) {
        (true, true) | (false, false) => tb > fb,
        (false, true) => tb > fb,
        (true, false) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn dag_subst_and_predicates_stay_linear_on_ternary_fn_chain() {
        let mut tys = Interner::new();
        let p = ParamId(0);
        let tp = tys.mk(TyKind::Param(p));
        let mut cur = tys.func(&[tp, tp], tp);
        for _ in 1..=24 {
            cur = tys.func(&[cur, cur], cur);
        }
        assert!(!tys.overflowed, "n=24 ternary fn DAG should fit MAX_TY_DEPTH");
        assert!(tys.has_param(cur), "expected parameter in generic DAG");
        assert!(tys.contains_param(cur, p), "expected ParamId(0) in generic DAG");
        assert!(!tys.contains_param(cur, ParamId(1)), "unexpected ParamId(1)");
        assert!(!tys.has_error(cur), "unexpected error flag on clean DAG");

        let t0 = Instant::now();
        let inst = tys.subst(cur, &[(p, I32)]);
        assert!(t0.elapsed() < Duration::from_millis(100), "subst took {:?}", t0.elapsed());
        assert!(!tys.overflowed, "subst on n=24 DAG should not overflow");
        assert!(!tys.has_param(inst), "substituted DAG must have no free params");
        assert!(tys.tree_size(inst) > 1_000_000_000, "expected huge tree_size");
    }

    #[test]
    fn shallow_wide_dag_hits_step_budget_without_depth_overflow() {
        let mut tys = Interner::new();
        let p = ParamId(0);
        let tp = tys.mk(TyKind::Param(p));
        // Build MAX_TY_OP_STEPS + 5 distinct depth-1 Adt(DefId(i), [tp]) nodes, then wrap in depth-2 Fn.
        let count = MAX_TY_OP_STEPS + 5;
        let mut params = Vec::with_capacity(count);
        for i in 0..count {
            params.push(tys.adt(DefId(i as u32), &[tp]));
        }
        let big = tys.func(&params, tp);
        assert_eq!(tys.depth(big), 2);
        assert!(!tys.overflowed, "construction of depth-2 wide DAG fits MAX_TY_COUNT");

        let t0 = Instant::now();
        let out = tys.subst(big, &[(p, I32)]);
        assert!(t0.elapsed() < Duration::from_secs(1), "step-budgeted subst took {:?}", t0.elapsed());
        assert_eq!(out, ERROR, "expected ERROR when step budget is exceeded");
        assert!(tys.overflowed, "expected overflowed flag on step budget exhaustion");
    }
}
