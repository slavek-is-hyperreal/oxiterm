//! Capability erasure (stage 8.IR2, slice S1; spec 3.2 and the S1 row of section 11).
//!
//! The lowering types host handles as `cap I`. The Wasm backend knows nothing of them: before layout every `cap`
//! becomes `i32` and `cap.none` becomes `const 0` (the same constant the v1 lowering emitted). The result must be
//! the module the v1 lowering produced, because the final Wasm has to be byte-identical (PG-1).
//!
//! Facts are erased here too (stage 8.IR2, slice S5; spec 6.4 and F-7). A `refine` has no code: its result is
//! replaced by its operand everywhere and the instruction goes, so it costs no instruction and no local. The one
//! thing a backend takes from a fact is read here, off the type of the operand at the use: an `unopt` whose
//! operand carries `NonNull` becomes the plain `opt` alias (`get; set`, no null test). There is no side table; the
//! refined types are dropped afterwards. `assert.fact` stays (`#check_facts` builds) with its operand replaced.
//!
//! One thing is not a plain type substitution. The lowering names some generated types and functions by the *mangled
//! type* they are about, so a program that uses `Log` and `i32` the same way gets two of each, where v1 (with both
//! as `i32`) got one: the cells of captured variables (`Cell_*`), the boxes of nullable scalars (`Nb_*`), the
//! `Pending`/`Task`/`Scope` types (`OxPend_*`, `OxTask_*`, `OxScope_*`), the root and spawn thunks of `async_types.rs`
//! with their environments, and the array/equality/hash helpers (`lw.arr_*`, `lw.eq.*`, `lw.hash.*`). After erasure
//! the two are identical, and this pass merges them: the first of a group stays (it is where v1 created the one),
//! the later ones are dropped and every reference is redirected. Nothing else is merged: closure environments of user
//! closures get a fresh type per closure and user structs stay what they are (`struct A { x: i32 }` and
//! `struct B { x: Log }` remain two types, as they are in v1).
use oxiscript_ir::{Const, Func, Module, Op, Ty, TypeKind, ValueId};
use std::borrow::Cow;
use std::collections::HashMap;

const TYPE_PREFIXES: [&str; 5] = ["Cell_", "Nb_", "OxPend_", "OxTask_", "OxScope_"];
const THUNK_PREFIXES: [&str; 4] = ["async.root_poll.", "async.root_cancel.", "async.spawn_poll.", "async.spawn_cancel."];
const HELPER_PREFIXES: [&str; 3] = ["lw.arr_", "lw.eq.", "lw.hash."];

fn erase_ty(t: &mut Ty) {
    match t {
        Ty::Cap(_) => *t = Ty::I32,
        Ty::Refined(b, _) => {
            erase_ty(b);
            *t = (**b).clone();
        }
        Ty::Array(e) | Ty::Opt(e) => erase_ty(e),
        Ty::Fn(sig) => sig.params.iter_mut().chain(sig.rets.iter_mut()).for_each(erase_ty),
        _ => {}
    }
}

fn erase_types(m: &mut Module) {
    for d in &mut m.types {
        match &mut d.kind {
            TypeKind::Struct { fields } | TypeKind::Closure { captures: fields } => fields.iter_mut().for_each(|f| erase_ty(&mut f.ty)),
            TypeKind::Union { variants } => variants.iter_mut().flat_map(|v| v.fields.iter_mut()).for_each(|f| erase_ty(&mut f.ty)),
        }
    }
    for i in &mut m.imports {
        i.sig.params.iter_mut().chain(i.sig.rets.iter_mut()).for_each(erase_ty);
    }
    for g in &mut m.globals {
        erase_ty(&mut g.ty);
    }
    for f in &mut m.funcs {
        f.values.iter_mut().for_each(|v| erase_ty(&mut v.ty));
        f.rets.iter_mut().for_each(erase_ty);
        for b in &mut f.blocks {
            for i in &mut b.insts {
                match &mut i.op {
                    Op::CapNone => i.op = Op::Const(Const::Int(0)),
                    // facts are erased with the type; the instruction is an alias of its operand and has no code
                    _ => {}
                }
            }
        }
    }
}

fn is_thunk(name: &str) -> bool {
    THUNK_PREFIXES.iter().any(|p| name.starts_with(p))
}

/// The family of a generated function: only members of one family are ever merged. v1 itself has pairs that are
/// identical in content and distinct in purpose (the environment and the cancel function of a root thunk against the
/// `cenv` and the cancel function of a spawn thunk over the same `Pending` type), and those must stay two.
fn family(name: &str) -> Option<String> {
    if let Some(p) = THUNK_PREFIXES.iter().find(|p| name.starts_with(**p)) {
        return Some((*p).to_string());
    }
    // `lw.arr_foreach.<key>`: the helper kind is the part before the mangled type key
    HELPER_PREFIXES.iter().find(|p| name.starts_with(**p)).map(|_| {
        let mut parts = name.splitn(3, '.');
        format!("{}.{}", parts.next().unwrap_or(""), parts.next().unwrap_or(""))
    })
}

/// The key two functions must share to be merged: their family and everything but the name.
fn func_key(f: &Func, fam: &str) -> String {
    let mut c = f.clone();
    c.name.clear();
    format!("{fam}|{c:?}")
}

/// Merge generated types and functions that became identical (see the module comment). Total: no panics, no
/// indexing by ids; bounded by the number of declarations (every round removes at least one or stops).
fn merge(m: &mut Module) {
    loop {
        // environment types of the thunks: the first parameter of a thunk is `ref Env`; an environment belongs to the
        // family of the thunk that takes it (a root thunk pair shares one, the spawn poll and cancel thunks have one each)
        let mut env: HashMap<String, String> = HashMap::new();
        for f in m.funcs.iter().filter(|f| is_thunk(&f.name)) {
            if let (Some(p), Some(fam)) = (f.params.first(), family(&f.name)) {
                if let Ty::Ref(n) = f.ty(p.value) {
                    let fam = if fam.starts_with("async.root_") { "async.root_".to_string() } else { fam };
                    env.insert(n.clone(), fam);
                }
            }
        }
        let mut types: HashMap<String, String> = HashMap::new();
        let mut seen: HashMap<String, String> = HashMap::new();
        for d in &m.types {
            let fam = match TYPE_PREFIXES.iter().find(|p| d.name.starts_with(**p)) {
                Some(p) => (*p).to_string(),
                None => match env.get(&d.name) {
                    Some(f) => format!("env:{f}"),
                    None => continue,
                },
            };
            let key = format!("{fam}|{:?}|{:?}", d.attrs, d.kind);
            match seen.get(&key) {
                Some(rep) => {
                    types.insert(d.name.clone(), rep.clone());
                }
                None => {
                    seen.insert(key, d.name.clone());
                }
            }
        }
        let mut funcs: HashMap<String, String> = HashMap::new();
        let mut seen_f: HashMap<String, String> = HashMap::new();
        for f in m.funcs.iter().filter(|f| !f.export) {
            let Some(fam) = family(&f.name) else { continue };
            match seen_f.get(&func_key(f, &fam)) {
                Some(rep) => {
                    funcs.insert(f.name.clone(), rep.clone());
                }
                None => {
                    seen_f.insert(func_key(f, &fam), f.name.clone());
                }
            }
        }
        if types.is_empty() && funcs.is_empty() {
            return;
        }
        m.types.retain(|d| !types.contains_key(&d.name));
        m.funcs.retain(|f| !funcs.contains_key(&f.name));
        m.rename_symbols(&types, &funcs);
    }
}

/// The module the backend compiles: `m` itself when it uses no capability type, else a copy with every `cap`
/// erased to `i32` and the duplicates merged.
pub fn erase_caps(m: &Module) -> Cow<'_, Module> {
    let (caps, facts) = (m.uses_caps(), uses_facts(m));
    if !caps && !facts {
        return Cow::Borrowed(m);
    }
    let mut c = m.clone();
    if facts {
        // first: it reads the refined types that `erase_types` drops
        erase_facts(&mut c);
    }
    if caps {
        erase_types(&mut c);
        merge(&mut c);
    }
    Cow::Owned(c)
}

/// Does any value of the module carry facts? (A `refine` result is a refined value, and `assert.fact` needs a refined
/// operand, so the types of the values tell: one scan of the value table, no walk over the instructions.)
fn uses_facts(m: &Module) -> bool {
    m.funcs.iter().any(|f| f.values.iter().any(|v| matches!(v.ty, Ty::Refined(..))))
}

fn erase_facts(m: &mut Module) {
    for f in &mut m.funcs {
        erase_facts_func(f);
    }
}

fn erase_facts_func(f: &mut Func) {
    // 1. the null test of an `unopt` whose operand carries `NonNull` (F-7: the fact is read off the operand's type)
    let Func { values, blocks, .. } = f;
    for b in blocks.iter_mut() {
        for i in &mut b.insts {
            if let Op::Unopt { val } = &i.op {
                if oxiscript_ir::facts::has_nonnull(&values[val.0 as usize].ty) {
                    i.op = Op::Opt { val: *val };
                }
            }
        }
    }
    // 2. a `refine` result is its operand
    let mut alias: HashMap<ValueId, ValueId> = HashMap::new();
    for b in blocks.iter() {
        for i in &b.insts {
            if let (Op::Refine { val, .. }, Some(r)) = (&i.op, i.results.first()) {
                alias.insert(*r, *val);
            }
        }
    }
    if !alias.is_empty() {
        let root = |mut v: ValueId| {
            // chains are acyclic (a refine result is defined after its operand); bounded all the same
            let mut n = 0;
            while let Some(x) = alias.get(&v) {
                v = *x;
                n += 1;
                if n > alias.len() {
                    break;
                }
            }
            v
        };
        for b in blocks.iter_mut() {
            b.insts.retain(|i| !matches!(i.op, Op::Refine { .. }));
            for i in &mut b.insts {
                for o in i.op.operands_mut() {
                    *o = root(*o);
                }
                for o in i.op.fact_operands_mut() {
                    *o = root(*o);
                }
            }
            for o in b.term.operands_mut() {
                *o = root(*o);
            }
        }
    }
    values.iter_mut().for_each(|v| erase_ty(&mut v.ty));
    oxiscript_ir::build::renumber(f);
}
