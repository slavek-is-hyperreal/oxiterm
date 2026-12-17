//! Renaming of declared types and functions across a whole module (every reference is rewritten).
//!
//! Used by the differential harness (to compare modules that differ only in generated names) and by the
//! code generator's capability erasure, which merges generated types and functions that become identical.

use crate::types::*;
use std::collections::HashMap;

impl Ty {
    /// Apply `f` to the name of every `ref` type inside this type.
    pub fn map_ref_names(&mut self, f: &mut dyn FnMut(&mut String)) {
        match self {
            Ty::Ref(n) => f(n),
            Ty::Array(e) | Ty::Opt(e) | Ty::Refined(e, _) => e.map_ref_names(f),
            Ty::Fn(sig) => sig.map_ref_names(f),
            _ => {}
        }
    }
}

impl Sig {
    /// Apply `f` to the name of every `ref` type inside this signature.
    pub fn map_ref_names(&mut self, f: &mut dyn FnMut(&mut String)) {
        self.params
            .iter_mut()
            .chain(self.rets.iter_mut())
            .for_each(|t| t.map_ref_names(f));
    }
}

impl Module {
    /// Rename declared types (`types`) and defined functions (`funcs`): old name to new name. Names that are not
    /// in a map are kept. Every reference is rewritten: type references in value types, parameters, results,
    /// fields, captures, imports and globals; `alloc`/`getfield`/`setfield` type names; `closure.new`'s environment
    /// type and function; direct calls of renamed functions. Attribute arguments are left as they are.
    pub fn rename_symbols(&mut self, types: &HashMap<String, String>, funcs: &HashMap<String, String>) {
        let mut ty_name = |n: &mut String| {
            if let Some(x) = types.get(n.as_str()) {
                n.clone_from(x);
            }
        };
        for d in &mut self.types {
            ty_name(&mut d.name);
            match &mut d.kind {
                TypeKind::Struct { fields } | TypeKind::Closure { captures: fields } => {
                    for f in fields.iter_mut() {
                        f.ty.map_ref_names(&mut ty_name);
                    }
                }
                TypeKind::Union { variants } => {
                    for f in variants.iter_mut().flat_map(|v| v.fields.iter_mut()) {
                        f.ty.map_ref_names(&mut ty_name);
                    }
                }
            }
        }
        for i in &mut self.imports {
            i.sig.map_ref_names(&mut ty_name);
        }
        for g in &mut self.globals {
            g.ty.map_ref_names(&mut ty_name);
        }
        for f in &mut self.funcs {
            if let Some(x) = funcs.get(f.name.as_str()) {
                f.name.clone_from(x);
            }
            for v in &mut f.values {
                v.ty.map_ref_names(&mut ty_name);
            }
            for t in &mut f.rets {
                t.map_ref_names(&mut ty_name);
            }
            for b in &mut f.blocks {
                for i in &mut b.insts {
                    match &mut i.op {
                        Op::Alloc(t) => ty_name(&mut t.ty),
                        Op::GetField { field, .. } | Op::SetField { field, .. } => ty_name(&mut field.ty),
                        Op::ClosureNew { env, func, .. } => {
                            ty_name(env);
                            if let Some(x) = funcs.get(func.as_str()) {
                                func.clone_from(x);
                            }
                        }
                        Op::Call { callee, .. } => {
                            if let Some(x) = funcs.get(callee.as_str()) {
                                callee.clone_from(x);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}
