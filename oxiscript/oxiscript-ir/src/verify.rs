//! Structural and type verifier. Producers (slice 8.L, passes) must emit
//! verified IR; consumers (8.G, 8.M) may assume it. The verifier checks
//! typing, SSA dominance and symbol resolution; it does **not** check
//! reference-count balance (that is the RC-balance checker of slice 8.M,
//! specified against the ownership table in `docs/oxiscript/ir.md`).

use crate::bounds::{self, op_resz, Resz};
use crate::types::*;
use oxiscript_abi::WasmTy;
use std::collections::{HashMap, HashSet};
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifyError {
    pub func: Option<String>,
    /// The stable rule id of the spec (`O-1`, `V-ATTR-2`, ...), empty for the v1 checks that have none.
    pub rule: &'static str,
    pub msg: String,
}

impl fmt::Display for VerifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rule = if self.rule.is_empty() { String::new() } else { format!("[{}] ", self.rule) };
        match &self.func {
            Some(n) => write!(f, "@{n}: {rule}{}", self.msg),
            None => write!(f, "{rule}{}", self.msg),
        }
    }
}

impl std::error::Error for VerifyError {}

/// Options chosen by the **trusted toolchain**, never by the module itself.
#[derive(Clone, Copy, Debug, Default)]
pub struct VerifyOptions {
    /// Permit `ptr`, `load`/`store`, `intrinsic`, ptr bitcasts and reserved
    /// export names: only for the runtime-support module that implements the
    /// ABI itself (slice 8.M). A module declaring `#raw_memory` is rejected
    /// unless this is set, and setting it does not need the attribute.
    pub allow_raw_memory: bool,
    /// Permit custom 8.N user-bridge `oxi:rt` imports (`oxb_u_*` and
    /// `oxb_take_{i32,i64,f32,f64}`) linked from local/inline Rust crates.
    pub allow_user_bridge: bool,
    /// How much to verify (stage 8.IR2 S4, spec 3.7).
    pub level: VerifyLevel,
}

/// The depth of verification (spec 3.7).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VerifyLevel {
    /// Types, SSA, symbols, capabilities, facts, attributes (V-ATTR-2): every v1 check and the v2 rules.
    #[default]
    Core,
    /// `Core` plus the static owned-count model of `ir.md` section 4 (today's `opt::check_func`), run on every
    /// function except the exempt ones (split-generated poll and cancel bodies, pre-split and fact forms). Its
    /// violations are errors. The extended checks (O-1 on every use, O-2, O-4/O-4b, V-ATTR-3) are only reported
    /// by [`crate::ownership_ext::ownership_report`] at this level (stage 8.IR2 S4; spec 11).
    Ownership,
    /// `Ownership` where the extended checks are errors too (the mode S6 makes mandatory; used by the
    /// mutation tests of S4).
    OwnershipStrict,
}

/// Verify with default (untrusted) options.
pub fn verify(m: &Module) -> Vec<VerifyError> {
    verify_with(m, VerifyOptions::default())
}

/// Verify with explicit options. Never panics, whatever the module contains.
pub fn verify_with(m: &Module, opts: VerifyOptions) -> Vec<VerifyError> {
    let mut v = Verifier {
        m,
        opts,
        errs: Vec::new(),
        func: None,
        field_ix: HashMap::new(),
        consts: HashMap::new(),
        calls: None,
    };
    v.ids_prepass();
    if !v.errs.is_empty() {
        return v.errs; // later checks index by id
    }
    v.module();
    v.effects_attrs();
    if v.errs.is_empty() && opts.level != VerifyLevel::Core {
        let rep = crate::ownership_ext::ownership_report(m);
        v.errs.extend(rep.errors);
        if opts.level == VerifyLevel::OwnershipStrict {
            v.errs.extend(rep.extended);
        }
    }
    v.errs
}

/// Verify one function of `m` (core rules only) without building the module-wide tables again: what a producer needs
/// to test a change before committing to it. `calls` caches the resize summaries across calls (F-6). The function
/// must be numbered canonically (`build::renumber`) and may be a changed copy of one of `m`.
#[allow(clippy::implicit_hasher)]
pub fn verify_func(m: &Module, f: &Func, calls: &mut Option<std::rc::Rc<HashMap<String, Resz>>>) -> Vec<VerifyError> {
    let mut v = Verifier {
        m,
        opts: VerifyOptions::default(),
        errs: Vec::new(),
        func: Some(f.name.clone()),
        field_ix: HashMap::new(),
        consts: HashMap::new(),
        calls: calls.take(),
    };
    v.function(f);
    *calls = v.calls.take();
    v.errs
}

/// Convenience: `Ok(())` or the first error (default options).
pub fn verify_ok(m: &Module) -> Result<(), VerifyError> {
    verify_ok_with(m, VerifyOptions::default())
}

pub fn verify_ok_with(m: &Module, opts: VerifyOptions) -> Result<(), VerifyError> {
    match verify_with(m, opts).into_iter().next() {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// The Wasm value type a value of this IR type occupies (all managed
/// references and `ptr` are `i32`).
pub fn wasm_class(t: &Ty) -> WasmTy {
    match t {
        Ty::I64 | Ty::U64 => WasmTy::I64,
        Ty::F32 => WasmTy::F32,
        Ty::F64 => WasmTy::F64,
        _ => WasmTy::I32,
    }
}

/// Does the integer constant fit the type?
pub fn int_fits(t: &Ty, v: i128) -> bool {
    match t {
        Ty::I8 => (-128..=127).contains(&v),
        Ty::I16 => (-32768..=32767).contains(&v),
        Ty::I32 => (i32::MIN as i128..=i32::MAX as i128).contains(&v),
        Ty::I64 => (i64::MIN as i128..=i64::MAX as i128).contains(&v),
        Ty::U8 => (0..=255).contains(&v),
        Ty::U16 => (0..=65535).contains(&v),
        Ty::U32 | Ty::Ptr => (0..=u32::MAX as i128).contains(&v),
        Ty::U64 => (0..=u64::MAX as i128).contains(&v),
        _ => false,
    }
}

struct Verifier<'a> {
    m: &'a Module,
    opts: VerifyOptions,
    errs: Vec<VerifyError>,
    func: Option<String>,
    /// Field slice address -> name index, built lazily (keeps field lookups O(1)).
    field_ix: HashMap<usize, HashMap<&'a str, &'a Field>>,
    /// The integer constants of the function being verified (only filled for functions with refined values, S5):
    /// what J0 and the constant arguments of refined block parameters (V-TYPE-3) look at.
    consts: HashMap<ValueId, i128>,
    /// Resize summaries of the functions of the module (F-6), built once for a module with an `inbounds` fact.
    calls: Option<std::rc::Rc<HashMap<String, Resz>>>,
}

/// What F-6 needs about the function being verified (only built when it has an `inbounds` fact): the `refine` roots,
/// the loop-nesting forest with what each loop may resize, what the whole function may resize, and, per block, the
/// positions of the instructions that resize every array or arrays of one type. Every staleness query is then a
/// lookup (BA-IR2-04: walking the instructions or the blocks at every use was quadratic).
struct FactEnv {
    roots: HashMap<ValueId, ValueId>,
    forest: bounds::LoopForest,
    loop_resz: Vec<Resz>,
    fn_resz: Resz,
    pos_all: Vec<Vec<usize>>,
    pos_key: Vec<HashMap<String, Vec<usize>>>,
}

impl FactEnv {
    fn new(f: &Func, reach: &[bool], forest: bounds::LoopForest, calls: &HashMap<String, Resz>) -> FactEnv {
        let n = f.blocks.len();
        let mut pos_all: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut pos_key: Vec<HashMap<String, Vec<usize>>> = vec![HashMap::new(); n];
        let mut loop_resz = vec![Resz::default(); forest.header.len()];
        let mut fn_resz = Resz::default();
        for (bi, b) in f.blocks.iter().enumerate() {
            let mut r = Resz::default();
            for (ii, i) in b.insts.iter().enumerate() {
                let o = op_resz(f, &i.op, calls);
                if o.all {
                    pos_all[bi].push(ii);
                    r.all = true;
                }
                for t in o.tys {
                    pos_key[bi].entry(t.clone()).or_default().push(ii);
                    r.tys.insert(t);
                }
            }
            if matches!(b.term, Terminator::Await { .. }) {
                r.all = true;
            }
            if !reach[bi] {
                continue;
            }
            fn_resz.all |= r.all;
            fn_resz.tys.extend(r.tys.iter().cloned());
            if let Some(l) = forest.inner[bi] {
                loop_resz[l].all |= r.all;
                loop_resz[l].tys.extend(r.tys);
            }
        }
        // children first (a parent has a larger number)
        for l in 0..loop_resz.len() {
            if let Some(p) = forest.parent[l] {
                let c = loop_resz[l].clone();
                loop_resz[p].all |= c.all;
                loop_resz[p].tys.extend(c.tys);
            }
        }
        FactEnv { roots: bounds::refine_map(f), forest, loop_resz, fn_resz, pos_all, pos_key }
    }

    /// Can the array type `key` have been resized on a path from the definition `d` to the use `u` (F-6, spec 6.3)?
    /// Same block: the instructions between. Otherwise the innermost loop that contains both, or the whole function.
    fn stale(&self, d: (usize, i64), u: (usize, i64), key: &str) -> bool {
        if d.0 == u.0 {
            if d.1 >= u.1 {
                return true;
            }
            let lo = usize::try_from(d.1 + 1).unwrap_or(0);
            let hi = usize::try_from(u.1).unwrap_or(0);
            let within = |ps: &[usize]| {
                let k = ps.partition_point(|&p| p < lo);
                ps.get(k).is_some_and(|&p| p < hi)
            };
            return self.pos_all.get(d.0).is_some_and(|ps| within(ps)) || self.pos_key.get(d.0).and_then(|m| m.get(key)).is_some_and(|ps| within(ps));
        }
        let inner = |b: usize| self.forest.inner.get(b).copied().flatten();
        match self.forest.common(inner(d.0), inner(u.0)) {
            Some(l) => self.loop_resz[l].hits(key),
            None => self.fn_resz.hits(key),
        }
    }
}

impl<'a> Verifier<'a> {
    fn e(&mut self, msg: impl Into<String>) {
        self.errs.push(VerifyError {
            func: self.func.clone(),
            rule: "",
            msg: msg.into(),
        });
    }

    /// An error carrying a rule id of the spec.
    fn er(&mut self, rule: &'static str, msg: impl Into<String>) {
        self.errs.push(VerifyError {
            func: self.func.clone(),
            rule,
            msg: msg.into(),
        });
    }

    /// V-ATTR-2: a function's `#effects(...)` attribute, when present, names at least every computed effect
    /// (`alloc`, `panic`, `host:<name>`, `loops`, `recursion`); an absent attribute means "unknown" and is not
    /// checked. The computation runs only when an attribute is present.
    fn effects_attrs(&mut self) {
        let m = self.m;
        if !m.funcs.iter().any(|f| f.attrs.iter().any(|a| a.name == "effects")) {
            return;
        }
        let tg = crate::type_graph::TypeGraph::build(m);
        let sums = crate::effects::summarize_funcs(m, &tg);
        for (f, fe) in m.funcs.iter().zip(&sums) {
            let Some(a) = f.attrs.iter().find(|a| a.name == "effects") else { continue };
            for need in crate::effects::required_effect_names(fe) {
                if !a.args.contains(&need) {
                    self.errs.push(VerifyError {
                        func: Some(f.name.clone()),
                        rule: "V-ATTR-2",
                        msg: format!("#effects does not list `{need}`, which the function can do (directly or through a call)"),
                    });
                }
            }
        }
    }

    fn unique<'b>(&mut self, what: &str, names: impl Iterator<Item = &'b str>) {
        let mut seen = HashSet::new();
        for n in names {
            if !seen.insert(n) {
                self.e(format!("duplicate {what} `{n}`"));
            }
        }
    }

    /// Module-wide structural pre-pass: every id and block target is in
    /// range and value numbering is canonical (textual definition order).
    /// Nothing else runs until this passes, so no later check can index out
    /// of range (including through callee signatures).
    fn ids_prepass(&mut self) {
        let m = self.m;
        // depth and size first: later checks recurse over types (compare, clone, print)
        let mut deep = false;
        let mut huge = false;
        let mut chk = |t: &Ty| {
            let mut budget = MAX_TYPE_NODES;
            match type_complexity(t, 1, &mut budget) {
                TypeLimit::Ok => {}
                TypeLimit::TooDeep => deep = true,
                TypeLimit::TooLarge => huge = true,
            }
        };
        for d in &m.types {
            match &d.kind {
                TypeKind::Struct { fields } => fields.iter().for_each(|f| chk(&f.ty)),
                TypeKind::Closure { captures } => captures.iter().for_each(|f| chk(&f.ty)),
                TypeKind::Union { variants } => variants
                    .iter()
                    .flat_map(|v| v.fields.iter())
                    .for_each(|f| chk(&f.ty)),
            }
        }
        for i in &m.imports {
            i.sig
                .params
                .iter()
                .chain(i.sig.rets.iter())
                .for_each(&mut chk);
        }
        m.globals.iter().for_each(|g| chk(&g.ty));
        for f in &m.funcs {
            f.values.iter().for_each(|v| chk(&v.ty));
            f.rets.iter().for_each(&mut chk);
        }
        if deep {
            self.e(format!("a type nests deeper than {MAX_TYPE_DEPTH} levels"));
            return;
        }
        if huge {
            self.e(format!("a type exceeds {MAX_TYPE_NODES} nodes"));
            return;
        }
        for f in &m.funcs {
            self.func = Some(f.name.clone());
            let nvals = f.values.len();
            let nblocks = f.blocks.len();
            if nblocks == 0 {
                self.e("function has no blocks");
                continue;
            }
            let mut next = 0usize;
            let mut def = |this: &mut Self, v: ValueId| {
                if v.0 as usize != next {
                    this.e(format!(
                        "non-canonical value numbering: expected id {next}, found {} (ids follow textual definition order)",
                        v.0
                    ));
                }
                next += 1;
            };
            for p in &f.params {
                def(self, p.value);
            }
            for b in &f.blocks {
                for p in &b.params {
                    def(self, *p);
                }
                for i in &b.insts {
                    for r in &i.results {
                        def(self, *r);
                    }
                }
            }
            if next != nvals {
                self.e(format!("{nvals} value slots but {next} definitions"));
            }
            for v in &f.values {
                for o in v.ty.fact_operands() {
                    if o.0 as usize >= nvals {
                        self.e(format!("value %{}: fact operand id {} out of range", v.name, o.0));
                    }
                }
            }
            for b in &f.blocks {
                for i in &b.insts {
                    for o in i.op.operands().into_iter().chain(i.op.fact_operands()) {
                        if o.0 as usize >= nvals {
                            self.e(format!(
                                "block `{}`: operand id {} out of range",
                                b.label, o.0
                            ));
                        }
                    }
                }
                for o in b.term.operands() {
                    if o.0 as usize >= nvals {
                        self.e(format!(
                            "block `{}`: operand id {} out of range",
                            b.label, o.0
                        ));
                    }
                }
                for t in b.term.targets() {
                    if t.block.0 as usize >= nblocks {
                        self.e(format!(
                            "block `{}`: branch to unknown block {}",
                            b.label, t.block.0
                        ));
                    }
                }
            }
        }
        self.func = None;
    }

    fn module(&mut self) {
        let m = self.m;
        if m.has_attr("raw_memory") && !self.opts.allow_raw_memory {
            self.e("#raw_memory modules may only be verified by the trusted toolchain (VerifyOptions::allow_raw_memory)");
        }
        for a in &m.attrs {
            self.attr_ok(a, "module");
        }
        self.unique("type", m.types.iter().map(|t| t.name.as_str()));
        self.unique(
            "symbol",
            m.imports
                .iter()
                .map(|i| i.name.as_str())
                .chain(m.funcs.iter().map(|f| f.name.as_str())),
        );
        self.unique("data", m.data.iter().map(|d| d.name.as_str()));
        self.unique("global", m.globals.iter().map(|g| g.name.as_str()));
        for n in m
            .imports
            .iter()
            .map(|i| &i.name)
            .chain(m.funcs.iter().map(|f| &f.name))
            .chain(m.data.iter().map(|d| &d.name))
            .chain(m.globals.iter().map(|g| &g.name))
        {
            if !valid_name(n) {
                self.e(format!("invalid symbol name `{n}` (use [A-Za-z0-9_.])"));
            }
        }

        for t in &m.types {
            if !valid_ident(&t.name) {
                self.e(format!("invalid type name `{}`", t.name));
            }
            for a in &t.attrs {
                self.attr_ok(a, &format!("type {}", t.name));
            }
            let groups: Vec<(&str, &Vec<Field>)> = match &t.kind {
                TypeKind::Struct { fields } => vec![("", fields)],
                TypeKind::Closure { captures } => vec![("", captures)],
                TypeKind::Union { variants } => {
                    self.unique("variant", variants.iter().map(|v| v.name.as_str()));
                    variants
                        .iter()
                        .map(|v| (v.name.as_str(), &v.fields))
                        .collect()
                }
            };
            for (vname, fields) in groups {
                if !vname.is_empty() && !valid_field_name(vname) {
                    self.e(format!("invalid variant name `{vname}`"));
                }
                self.unique("field", fields.iter().map(|f| f.name.as_str()));
                for f in fields {
                    if !valid_field_name(&f.name) {
                        self.e(format!("invalid field name `{}.{}`", t.name, f.name));
                    }
                    self.ty_valid(&f.ty, &format!("field `{}.{}`", t.name, f.name));
                }
            }
            self.check_colour_hints(t);
        }
        for i in &m.imports {
            self.import(i);
        }
        for g in &m.globals {
            self.ty_valid(&g.ty, &format!("global @{}", g.name));
            if g.ty.is_managed() && !matches!(g.ty, Ty::Opt(_)) {
                self.e(format!(
                    "global @{}: a managed global must be nullable (it starts null and has no initialiser)",
                    g.name
                ));
            }
            if let Some(c) = &g.init {
                if !g.ty.is_scalar() || !const_matches(c, &g.ty) {
                    self.e(format!(
                        "global @{}: initialiser does not match type",
                        g.name
                    ));
                }
            }
        }
        let mut exported: HashSet<String> = HashSet::new();
        for f in &m.funcs {
            self.func = Some(f.name.clone());
            self.function(f);
            if f.export {
                let name = f
                    .attrs
                    .iter()
                    .find(|a| a.name == "export_name")
                    .and_then(|a| a.args.first())
                    .map_or(f.name.as_str(), String::as_str);
                if !self.opts.allow_raw_memory
                    && oxiscript_abi::exports::is_reserved_export_name(name)
                {
                    self.e(format!("export name `{name}` is reserved by the ABI"));
                }
                if !exported.insert(name.to_string()) {
                    self.e(format!("duplicate export name `{name}`"));
                }
            }
            self.func = None;
        }
    }

    fn attr_ok(&mut self, a: &Attr, ctx: &str) {
        if !valid_name(&a.name) {
            self.e(format!("{ctx}: invalid attribute name `{}`", a.name));
        }
    }

    fn import(&mut self, i: &Import) {
        let ctx = format!("import @{}", i.name);
        // `oxi:rt` is the linked runtime (8.N: the `rust:` bridge exports): resolved by the linker, never a host capability.
        let module_ok = i.module == "oxi:rt"
            || i
            .module
            .strip_prefix("host:")
            .and_then(|r| r.rsplit_once('@'))
            .is_some_and(|(n, v)| {
                !n.is_empty()
                    && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    && !v.is_empty()
                    && v.bytes().all(|b| b.is_ascii_digit())
                    && !v.starts_with('0')
                    && v.parse::<u32>().is_ok()
            });
        if !module_ok {
            self.e(format!(
                "{ctx}: import module `{}` must be `host:<name>@<version>` (no env/WASI imports)",
                i.module
            ));
        }
        if i.module == "oxi:rt" {
            if let Some(why) =
                crate::rt::check_rt_import_with(&i.field, &i.sig, self.opts.allow_user_bridge)
            {
                self.e(format!("{ctx}: {why}"));
            }
        }
        if i.field.is_empty() {
            self.e(format!("{ctx}: empty import field name"));
        }
        let raw = self.opts.allow_raw_memory;
        let flat = |t: &Ty| t.is_flat() && (raw || *t != Ty::Ptr);
        let scalar = |t: &Ty| t.is_scalar() && (raw || *t != Ty::Ptr);
        // V-OP-HOST: in a module that uses capability types the first parameter of a host import is the
        // capability of the import's own interface (a v1 module, without any `cap`, passes plain `i32` handles)
        if i.module != "oxi:rt" && self.m.uses_caps() {
            let want = Ty::Cap(i.module.clone());
            if i.sig.params.first() != Some(&want) {
                self.e(format!(
                    "{ctx}: V-OP-HOST: the first parameter of a host import must be `{}`",
                    crate::print::ty_text(&want)
                ));
            }
        }
        for t in i.sig.params.iter().chain(i.sig.rets.iter()) {
            self.ty_valid(t, &ctx);
        }
        for t in &i.sig.params {
            // typed boundary: scalars, `str`, `[u8]` and consumed closures
            let ok = flat(t)
                || matches!(t, Ty::Str)
                || matches!(t, Ty::Array(e) if **e == Ty::U8)
                || matches!(t, Ty::Fn(sig) if sig.params.iter().all(|p| flat(p) || *p == Ty::Str || matches!(p, Ty::Array(e) if **e == Ty::U8)) && sig.rets.iter().all(&scalar));
            if !ok {
                self.e(format!(
                    "{ctx}: parameter type `{}` is not allowed on a host import (scalars, str, [u8], fn over those)",
                    crate::print::ty_text(t)
                ));
            }
        }
        for t in &i.sig.rets {
            if !scalar(t) {
                self.e(format!(
                    "{ctx}: host imports return flat scalars only, found `{}`",
                    crate::print::ty_text(t)
                ));
            }
        }
    }

    /// `#acyclic` must be true; `#acyclic` and `#cyclic` conflict.
    fn check_colour_hints(&mut self, t: &TypeDecl) {
        // V-TYPE-4: `#leaf` (no managed field at all, so releasing the object frees nothing else) is recomputed
        if t.attrs.iter().any(|a| a.name == "leaf") {
            let fields: Vec<&Field> = match &t.kind {
                TypeKind::Struct { fields } | TypeKind::Closure { captures: fields } => fields.iter().collect(),
                TypeKind::Union { variants } => variants.iter().flat_map(|v| v.fields.iter()).collect(),
            };
            if fields.iter().any(|f| f.ty.is_managed()) {
                self.e(format!("type {}: V-TYPE-4: #leaf but it has a managed field", t.name));
            }
        }
        let acyc = t.attrs.iter().any(|a| a.name == "acyclic");
        let cyc = t.attrs.iter().any(|a| a.name == "cyclic");
        if acyc && cyc {
            self.e(format!("type {}: #acyclic and #cyclic conflict", t.name));
        }
        if acyc && self.can_reach_itself(&t.name) {
            self.e(format!(
                "type {}: #acyclic but its field types can form a cycle (self reference or closure capture)",
                t.name
            ));
        }
    }

    /// Conservative: true if `name` is reachable from its own fields through
    /// `ref` types, arrays and nullable forms, or any field is a closure type
    /// (a closure may capture the object).
    fn can_reach_itself(&self, name: &str) -> bool {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut stack: Vec<&str> = vec![name];
        let mut first = true;
        while let Some(cur) = stack.pop() {
            if !first && cur == name {
                return true;
            }
            if !first && !seen.insert(cur) {
                continue;
            }
            first = false;
            let Some(d) = self.m.type_decl(cur) else {
                continue;
            };
            let fields: Vec<&Field> = match &d.kind {
                TypeKind::Struct { fields } => fields.iter().collect(),
                TypeKind::Closure { captures } => captures.iter().collect(),
                TypeKind::Union { variants } => {
                    variants.iter().flat_map(|v| v.fields.iter()).collect()
                }
            };
            for f in fields {
                let mut t = &f.ty;
                loop {
                    match t {
                        Ty::Array(e) | Ty::Opt(e) => t = e,
                        Ty::Ref(n) => {
                            stack.push(n.as_str());
                            break;
                        }
                        Ty::Fn(_) => return true,
                        _ => break,
                    }
                }
            }
        }
        false
    }

    fn ty_valid(&mut self, t: &Ty, ctx: &str) {
        let mut budget = MAX_TYPE_NODES;
        match type_complexity(t, 1, &mut budget) {
            TypeLimit::Ok => {}
            TypeLimit::TooDeep => {
                self.e(format!(
                    "{ctx}: type nests deeper than {MAX_TYPE_DEPTH} levels"
                ));
                return;
            }
            TypeLimit::TooLarge => {
                self.e(format!(
                    "{ctx}: type exceeds {MAX_TYPE_NODES} nodes"
                ));
                return;
            }
        }
        self.ty_valid_rec(t, ctx);
    }

    fn ty_valid_rec(&mut self, t: &Ty, ctx: &str) {
        match t {
            Ty::Ptr if !self.opts.allow_raw_memory => {
                self.e(format!(
                    "{ctx}: `ptr` is only allowed in trusted raw-memory modules"
                ));
            }
            Ty::Ref(n) => {
                if self.m.type_decl(n).is_none() {
                    self.e(format!("{ctx}: unknown type `{n}`"));
                }
            }
            Ty::Cap(i) => {
                if !valid_interface(i) {
                    self.e(format!("{ctx}: V-TYPE-1: `{i}` is not an interface name `host:<name>@<version>`"));
                }
            }
            Ty::Refined(..) => {
                self.e(format!("{ctx}: V-TYPE-2: a refined type can only be the type of a `refine` result"));
            }
            Ty::Array(e) => self.ty_valid_rec(e, ctx),
            Ty::Fn(sig) => {
                if sig.rets.len() > 1 {
                    self.e(format!("{ctx}: closure types have at most one result"));
                }
                for p in sig.params.iter().chain(sig.rets.iter()) {
                    self.ty_valid_rec(p, ctx);
                }
            }
            Ty::Opt(inner) => {
                if !matches!(**inner, Ty::Str | Ty::Ref(_) | Ty::Array(_) | Ty::Fn(_)) {
                    self.e(format!(
                        "{ctx}: only managed reference types can be nullable"
                    ));
                }
                self.ty_valid_rec(inner, ctx);
            }
            _ => {}
        }
    }

    /// V-TYPE-2 for the type of a `refine` result: kinds fit the base type, operands are well typed and the
    /// constants fit. (Dominance of the operands is checked with the other uses.)
    fn refined_ok(&mut self, f: &Func, base: &Ty, facts: &FactSet, ctx: &str) {
        if facts.0.is_empty() {
            self.e(format!("{ctx}: V-TYPE-2: a refined type has at least one fact"));
        }
        if matches!(base, Ty::Refined(..) | Ty::Cap(_)) {
            self.e(format!("{ctx}: V-TYPE-2: facts apply to plain types, and capabilities carry none"));
            return;
        }
        for fact in &facts.0 {
            match fact {
                Fact::Lt(o) | Fact::Le(o) | Fact::Ge(o) | Fact::Gt(o) | Fact::Ne(o) => {
                    if !base.is_int() {
                        self.e(format!("{ctx}: V-TYPE-2: an integer fact needs an integer type"));
                        continue;
                    }
                    match o {
                        FactOperand::Int(c) => {
                            if !int_fits(base, *c) {
                                self.e(format!("{ctx}: V-TYPE-2: fact constant {c} does not fit `{}`", crate::print::ty_text(base)));
                            }
                        }
                        FactOperand::Val(v) => {
                            if f.ty(*v).base() != base {
                                self.e(format!("{ctx}: V-TYPE-2: fact operand %{} has another integer type", f.value(*v).name));
                            }
                        }
                    }
                }
                Fact::InBounds(a) => {
                    if *base != Ty::I32 || !matches!(f.ty(*a).base(), Ty::Array(_) | Ty::Str) {
                        self.e(format!("{ctx}: V-TYPE-2: `inbounds(%a)` needs an `i32` and an array or string `%a`"));
                    }
                }
                Fact::NonNull => {
                    if !matches!(base, Ty::Opt(_)) {
                        self.e(format!("{ctx}: V-TYPE-2: `nonnull` needs a nullable managed type"));
                    }
                }
            }
        }
    }

    fn function(&mut self, f: &Func) {
        let nvals = f.values.len();
        if !valid_name(&f.name) {
            self.e(format!("invalid function name `{}`", f.name));
        }
        for a in &f.attrs {
            self.attr_ok(a, "function");
        }
        let has_facts = f.values.iter().any(|v| matches!(v.ty, Ty::Refined(..)));
        // the values whose type may carry facts: the result of a `refine` (F-1) and a block parameter of a block
        // other than the entry (J1b, V-TYPE-2); nothing else
        let mut refine_results: HashSet<ValueId> = HashSet::new();
        if has_facts {
            refine_results.extend(
                f.blocks
                    .iter()
                    .flat_map(|b| b.insts.iter())
                    .filter(|i| matches!(i.op, Op::Refine { .. }))
                    .flat_map(|i| i.results.iter().copied()),
            );
            refine_results.extend(f.blocks.iter().skip(1).flat_map(|b| b.params.iter().copied()));
        }
        for (vi, v) in f.values.iter().enumerate() {
            if !valid_name(&v.name) {
                self.e(format!(
                    "invalid value name `{}` (use [A-Za-z0-9_.])",
                    v.name
                ));
            }
            let ctx = format!("value %{}", v.name);
            match &v.ty {
                // V-TYPE-2: the only values that may carry facts are a `refine` result and a block parameter
                Ty::Refined(base, facts) if refine_results.contains(&ValueId(vi as u32)) => {
                    self.ty_valid(base, &ctx);
                    self.refined_ok(f, base, facts, &ctx);
                }
                t => self.ty_valid(t, &ctx),
            }
        }
        for r in &f.rets {
            self.ty_valid(r, "result");
        }
        for p in &f.params {
            if p.own && !f.ty(p.value).is_managed() {
                self.e(format!(
                    "parameter %{}: `own` applies to managed (reference-counted) types only",
                    f.value(p.value).name
                ));
            }
        }
        self.unique("value name", f.values.iter().map(|v| v.name.as_str()));
        self.unique("block label", f.blocks.iter().map(|b| b.label.as_str()));
        for b in &f.blocks {
            if !valid_ident(&b.label) {
                self.e(format!("invalid block label `{}`", b.label));
            }
            if b.borrowed.len() != b.params.len() {
                self.e(format!(
                    "block `{}`: `borrowed` flags length ({}) does not match block parameter count ({})",
                    b.label,
                    b.borrowed.len(),
                    b.params.len()
                ));
            }
            for (p, &bor) in b.params.iter().zip(&b.borrowed) {
                if bor && !f.ty(*p).is_managed() {
                    self.e(format!(
                        "block `{}` parameter %{}: `borrow` applies to managed (reference-counted) types only",
                        b.label,
                        f.value(*p).name
                    ));
                }
            }
        }
        if !f.blocks[0].params.is_empty() {
            self.e("entry block must not have parameters");
        }
        // V-CFG-2: nothing branches back to the entry block (a loop starts in a block of its own)
        for b in &f.blocks {
            if b.term.targets().iter().any(|t| t.block.0 == 0) {
                self.e(format!("block `{}`: V-CFG-2: a branch enters the entry block", b.label));
            }
        }
        // V-ASYNC-1: the pre-split data is gone from verified (split-form) modules
        if f.has_attr("async_body") {
            self.e("V-ASYNC-1: `#async_body` exists only in the pre-split form, which the split removes");
        }
        // V-ASYNC-1: a poll function is `(ref AF_f) -> i32`
        if f.has_attr("async_poll") && !(f.params.len() == 1 && matches!(f.ty(f.params[0].value), Ty::Ref(_)) && f.rets == [Ty::I32]) {
            self.e("V-ASYNC-1: an `#async_poll` function has the signature `(ref AF_f) -> i32`");
        }
        // V-ASYNC-2: `#uncharged(...)` is preserved metadata: names of existing blocks of `#async_poll` functions
        for a in f.attrs.iter().filter(|a| a.name == "uncharged") {
            if !f.has_attr("async_poll") {
                self.e("V-ASYNC-2: `#uncharged` belongs on an `#async_poll` function");
            }
            let labels: std::collections::HashSet<&str> = f.blocks.iter().map(|b| b.label.as_str()).collect();
            if let Some(n) = a.args.iter().find(|n| !labels.contains(n.as_str())) {
                self.e(format!("V-ASYNC-2: `#uncharged` names `{n}`, which is not a block of the function"));
            }
        }

        // definition sites (ids are canonical, checked by the pre-pass)
        let mut def: Vec<(usize, i64)> = vec![(0, -1); nvals];
        let mut k = f.params.len();
        for (bi, b) in f.blocks.iter().enumerate() {
            for _ in &b.params {
                def[k] = (bi, -1);
                k += 1;
            }
            for (ii, inst) in b.insts.iter().enumerate() {
                for _ in &inst.results {
                    def[k] = (bi, ii as i64);
                    k += 1;
                }
            }
        }

        // BA-R2-03: the `uninit` placeholder is never read. Its result may only be released (the first assignment
        // drops the placeholder), passed on as a branch argument (the variable's slot at a join) or written as a field
        // value (the cell of a captured variable, overwritten before any read); any other use (a field read, a call
        // argument, a retain, a return) reads through the zero reference.
        let uninit: HashSet<ValueId> = f
            .blocks
            .iter()
            .flat_map(|b| b.insts.iter())
            .filter(|i| matches!(i.op, Op::Uninit))
            .flat_map(|i| i.results.iter().copied())
            .collect();
        if !uninit.is_empty() {
            for b in &f.blocks {
                for inst in &b.insts {
                    if matches!(inst.op, Op::Release { .. }) {
                        continue;
                    }
                    // the value of a field write is moved, not read (the cell of a captured `let x: T;`)
                    let read = match &inst.op {
                        Op::SetField { obj, .. } => vec![*obj],
                        op => op.operands(),
                    };
                    for v in read {
                        if uninit.contains(&v) {
                            self.e(format!("block `{}`: the `uninit` placeholder %{} is read", b.label, f.value(v).name));
                        }
                    }
                }
                let read = match &b.term {
                    Terminator::Ret(vs) => vs.clone(),
                    Terminator::BrIf { cond, .. } => vec![*cond],
                    Terminator::Switch { value, .. } => vec![*value],
                    Terminator::Br(_) | Terminator::Trap(_) => vec![],
                    t @ Terminator::Await { .. } => t.operands(),
                };
                for v in read {
                    if uninit.contains(&v) {
                        self.e(format!("block `{}`: the `uninit` placeholder %{} is read", b.label, f.value(v).name));
                    }
                }
            }
        }

        self.consts.clear();
        if has_facts {
            for blk in &f.blocks {
                for i in &blk.insts {
                    if let (Op::Const(Const::Int(c)), Some(r)) = (&i.op, i.results.first()) {
                        self.consts.insert(*r, *c);
                    }
                }
            }
        }

        // dominators: Cooper-Harvey-Kennedy over reverse postorder (linear memory)
        let n = f.blocks.len();
        let succs: Vec<Vec<usize>> = f
            .blocks
            .iter()
            .map(|b| {
                b.term
                    .targets()
                    .iter()
                    .map(|t| t.block.0 as usize)
                    .collect()
            })
            .collect();
        let mut preds: Vec<Vec<usize>> = vec![vec![]; n];
        for (b, ss) in succs.iter().enumerate() {
            for s in ss {
                preds[*s].push(b);
            }
        }
        // iterative DFS postorder
        let mut po: Vec<usize> = vec![usize::MAX; n]; // postorder number
        let mut order: Vec<usize> = Vec::new();
        let mut visited = vec![false; n];
        let mut stack: Vec<(usize, usize)> = vec![(0, 0)];
        visited[0] = true;
        while let Some((b, i)) = stack.last_mut() {
            if *i < succs[*b].len() {
                let s = succs[*b][*i];
                *i += 1;
                if !visited[s] {
                    visited[s] = true;
                    stack.push((s, 0));
                }
            } else {
                po[*b] = order.len();
                order.push(*b);
                stack.pop();
            }
        }
        let reach = visited;
        let mut idom: Vec<usize> = vec![usize::MAX; n];
        idom[0] = 0;
        loop {
            let mut changed = false;
            for &b in order.iter().rev() {
                if b == 0 {
                    continue;
                }
                let mut new_idom = usize::MAX;
                for &p in &preds[b] {
                    if idom[p] == usize::MAX {
                        continue;
                    }
                    new_idom = if new_idom == usize::MAX {
                        p
                    } else {
                        let (mut x, mut y) = (p, new_idom);
                        while x != y {
                            while po[x] < po[y] {
                                x = idom[x];
                            }
                            while po[y] < po[x] {
                                y = idom[y];
                            }
                        }
                        x
                    };
                }
                if new_idom != usize::MAX && idom[b] != new_idom {
                    idom[b] = new_idom;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        // dominator tree intervals for O(1) dominance queries
        let mut children: Vec<Vec<usize>> = vec![vec![]; n];
        for b in 1..n {
            if reach[b] && idom[b] != usize::MAX {
                children[idom[b]].push(b);
            }
        }
        let (mut tin, mut tout) = (vec![0usize; n], vec![0usize; n]);
        let mut clock = 0usize;
        let mut st: Vec<(usize, usize)> = vec![(0, 0)];
        tin[0] = clock;
        clock += 1;
        while let Some((b, i)) = st.last_mut() {
            if *i < children[*b].len() {
                let c = children[*b][*i];
                *i += 1;
                tin[c] = clock;
                clock += 1;
                st.push((c, 0));
            } else {
                tout[*b] = clock;
                clock += 1;
                st.pop();
            }
        }
        let dominates = |a: usize, b: usize| tin[a] <= tin[b] && tout[b] <= tout[a];
        // V-CFG-3: the reachable CFG is reducible: every retreating edge of the depth-first order (an edge to a
        // block that is not earlier in reverse postorder) goes to a dominator of its source
        'cfg3: for (b, ss) in succs.iter().enumerate() {
            if !reach[b] {
                continue;
            }
            for &s in ss {
                if po[s] >= po[b] && !dominates(s, b) {
                    // one report per function: the first offending edge
                    self.e(format!(
                        "block `{}`: V-CFG-3: irreducible control flow (the edge to `{}` retreats to a block that does not dominate its source)",
                        f.blocks[b].label, f.blocks[s].label
                    ));
                    break 'cfg3;
                }
            }
        }

        // F-6: array facts need the loops and the resize sets (only for functions that have an `inbounds` fact)
        let has_bounds = has_facts
            && (f.values.iter().any(|v| matches!(&v.ty, Ty::Refined(_, fs) if fs.0.iter().any(|x| matches!(x, Fact::InBounds(_)))))
                || f.blocks.iter().flat_map(|b| &b.insts).any(|i| matches!(&i.op, Op::AssertFact { facts, .. } | Op::Refine { facts, .. } if facts.0.iter().any(|x| matches!(x, Fact::InBounds(_))))));
        let env: Option<FactEnv> = has_bounds.then(|| {
            let calls = self.calls.get_or_insert_with(|| std::rc::Rc::new(bounds::module_resz(self.m))).clone();
            let forest = bounds::loop_forest(&succs, &reach, &dominates, &tin);
            FactEnv::new(f, &reach, forest, &calls)
        });
        if has_facts {
            // J1b: the values a refined block parameter's facts name are defined strictly before its block
            for (bi, b) in f.blocks.iter().enumerate().skip(1) {
                for p in &b.params {
                    let Ty::Refined(_, fs) = f.ty(*p) else { continue };
                    if fs.0.iter().any(|x| matches!(x, Fact::InBounds(_))) {
                        self.er("F-6", format!("block `{}`: an array fact on a block parameter needs the staleness check of slice S7", b.label));
                    }
                    for o in fs.fact_operands() {
                        let (db, _) = def[o.0 as usize];
                        if reach[bi] && (db == bi || !reach[db] || !dominates(db, bi)) {
                            self.er("F-1", format!("block `{}`: fact operand %{} of a refined block parameter is not defined before the block", b.label, f.value(o).name));
                        }
                    }
                }
            }
        }
        for (bi, b) in f.blocks.iter().enumerate() {
            let check_use = |this: &mut Self, v: ValueId, at: i64| {
                let (db, di) = def[v.0 as usize];
                if !reach[bi] {
                    return;
                }
                let ok = if db == bi {
                    di < at
                } else {
                    reach[db] && dominates(db, bi)
                };
                if !ok {
                    this.e(format!(
                        "block `{}`: use of %{} is not dominated by its definition",
                        b.label, f.values[v.0 as usize].name
                    ));
                }
            };
            for (ii, inst) in b.insts.iter().enumerate() {
                for o in inst.op.operands() {
                    check_use(self, o, ii as i64);
                }
                for o in inst.op.fact_operands() {
                    check_use(self, o, ii as i64);
                }
                self.inst(f, b, inst);
                if let Op::Refine { val, facts } = &inst.op {
                    self.check_refine(f, bi, ii, *val, facts, &def, &preds, env.as_ref());
                }
                if let Some(env) = &env {
                    self.check_bounds_use(f, bi, ii, &inst.op, &def, env);
                }
            }
            for o in b.term.operands() {
                check_use(self, o, b.insts.len() as i64);
            }
            self.terminator(f, b);
            self.check_init(f, b);
        }
    }

    /// Straight-line initialisation rule: a freshly allocated object whose
    /// type has non-nullable managed fields may be used *only* by
    /// `setfield.init` (in the same block) until every such field is set.
    /// This makes uninitialised (null) non-nullable references unobservable.
    fn check_init(&mut self, f: &Func, b: &Block) {
        let ctx = format!("block `{}`", b.label);
        let mut fresh: HashMap<ValueId, HashSet<String>> = HashMap::new();
        let mut allocated_here: HashSet<ValueId> = HashSet::new();
        for inst in &b.insts {
            if let Op::SetField {
                field,
                obj,
                val,
                init,
            } = &inst.op
            {
                if *init && !allocated_here.contains(obj) {
                    self.e(format!("{ctx}: setfield.init requires an object allocated earlier in the same block"));
                }
                if fresh.contains_key(val) {
                    self.e(format!(
                        "{ctx}: an incompletely initialised object escapes into a field"
                    ));
                }
                if let Some(need) = fresh.get_mut(obj) {
                    if *init {
                        need.remove(&field.field);
                    } else if need.contains(&field.field) {
                        self.e(format!(
                            "{ctx}: first store to managed field `{}` must be `setfield.init`",
                            field.field
                        ));
                    }
                    if need.is_empty() {
                        fresh.remove(obj);
                    }
                }
                continue;
            }
            for o in inst.op.operands() {
                if fresh.contains_key(&o) {
                    self.e(format!(
                        "{ctx}: %{} is used before all its non-nullable managed fields are initialised with setfield.init",
                        f.value(o).name
                    ));
                }
            }
            if let (Op::Alloc(tr), Some(r)) = (&inst.op, inst.results.first()) {
                allocated_here.insert(*r);
                if let Some(d) = self.m.type_decl(&tr.ty) {
                    let fields: &[Field] = match (&d.kind, &tr.variant) {
                        (TypeKind::Struct { fields }, None) => fields,
                        (TypeKind::Closure { captures }, None) => captures,
                        (TypeKind::Union { variants }, Some(v)) => variants
                            .iter()
                            .find(|x| &x.name == v)
                            .map_or(&[][..], |x| &x.fields),
                        _ => &[],
                    };
                    let need: HashSet<String> = fields
                        .iter()
                        .filter(|x| x.ty.is_managed() && !matches!(x.ty, Ty::Opt(_)))
                        .map(|x| x.name.clone())
                        .collect();
                    if !need.is_empty() {
                        fresh.insert(*r, need);
                    }
                }
            }
        }
        for o in b.term.operands() {
            if fresh.contains_key(&o) {
                self.e(format!(
                    "{ctx}: %{} escapes before it is fully initialised",
                    f.value(o).name
                ));
            }
        }
    }

    fn sig_of(&self, callee: &str) -> Option<(Sig, Vec<bool>)> {
        if let Some(f) = self.m.func(callee) {
            return Some((f.sig(), f.params.iter().map(|p| p.own).collect()));
        }
        self.m
            .import(callee)
            .map(|i| (i.sig.clone(), vec![false; i.sig.params.len()]))
    }


    /// F-1, F-2, F-4: every fact of a `refine` has one justification (spec 8.IR2 6.2). J0: the operand is an integer
    /// constant that satisfies an integer fact with a constant operand. J1: the block has exactly one predecessor
    /// edge, the `then` or `els` edge of a `br_if` on a `cmp`, an `is_null` or the `not` of one, of the refined value,
    /// and the fact follows from the comparison on that edge. J3 (slice S7): (a) carry-over of a fact the operand's
    /// type carries (an `inbounds` fact only while no resize can have happened since, F-6), (b) `x < n`, `n` a
    /// length snapshot of `a`, and `x >= 0` give `inbounds(a)`, (c) `ge(0)` from an unsigned type or a weaker
    /// carried bound, (d) `ge(0)` of a trap-mode `add x, c` with `c` the constant 0 or 1 and `x` carrying `lt` and
    /// `ge(0)`, and the transitivity rules through constants. Integer facts and `NonNull` never become stale (F-6),
    /// so their availability is the dominance of the fact operands, checked with the other uses.
    #[allow(clippy::too_many_arguments)]
    fn check_refine(&mut self, f: &Func, bi: usize, ii: usize, val: ValueId, facts: &FactSet, def: &[(usize, i64)], preds: &[Vec<usize>], env: Option<&FactEnv>) {
        let carried: &[Fact] = match f.ty(val) {
            Ty::Refined(_, h) => &h.0,
            _ => &[],
        };
        let guard = edge_guard(f, bi, preds, def);
        let konst = |v: ValueId| self.consts.get(&v).copied();
        let mut bad: Vec<(&'static str, String)> = Vec::new();
        let text = |fact: &Fact| crate::print::facts_text(&FactSet(vec![fact.clone()]), &|v| format!("%{}", f.value(v).name));
        // the facts the new value is known to have so far (carried ones and the ones justified below): the premises of J3
        let mut avail: Vec<Fact> = carried.to_vec();
        let here = (bi, ii as i64);
        for fact in &facts.0 {
            if matches!(fact, Fact::InBounds(_)) {
                continue;
            }
            let ok = carried.contains(fact)
                || konst(val).is_some_and(|c| const_satisfies(c, fact))
                || guard.as_ref().is_some_and(|g| guard_gives(g, val, fact, &konst))
                || derived_int(f, val, fact, &avail, def, &konst);
            if ok {
                avail.push(fact.clone());
                continue;
            }
            let rule = if guard.is_none() && bi != 0 && preds.get(bi).is_some_and(|p| p.len() != 1) { "F-2" } else { "F-1" };
            let why = if rule == "F-2" {
                "the block of the `refine` must have exactly one predecessor edge, and that edge a `br_if` on the fact's comparison"
            } else {
                "no constant, edge guard, carried fact or derivation justifies it"
            };
            bad.push((rule, format!("block `{}`: fact `{}` of `refine %{}` is not justified: {why}", f.blocks[bi].label, text(fact), f.value(val).name)));
        }
        for fact in &facts.0 {
            let Fact::InBounds(a) = fact else { continue };
            let Some(env) = env else {
                bad.push(("F-4", format!("block `{}`: `{}` has no bounds environment", f.blocks[bi].label, text(fact))));
                continue;
            };
            let a_root = bounds::root(&env.roots, *a);
            let is_arr = matches!(f.ty(*a).base(), Ty::Array(_));
            let key = bounds::array_key(f.ty(*a));
            // carried: restated, the array may have been resized since
            if carried.contains(fact) {
                if is_arr && env.stale(def[val.0 as usize], here, &key) {
                    bad.push(("F-6", format!("block `{}`: `{}` of `refine %{}` may be stale: the array can be resized since the fact was established", f.blocks[bi].label, text(fact), f.value(val).name)));
                }
                continue;
            }
            // J3 (b): x < n, n a snapshot of the length of `a`, x >= 0
            let nonneg = avail.iter().any(|x| matches!(x, Fact::Ge(FactOperand::Int(k)) if *k >= 0) || matches!(x, Fact::Gt(FactOperand::Int(k)) if *k >= -1));
            let mut verdict: Option<(&'static str, &'static str)> = Some(("F-4", "no derivation gives `inbounds`: needs `lt(n)` with `n` a length snapshot of the array and `ge(0)`"));
            if nonneg && *f.ty(val).base() == Ty::I32 {
                for x in &avail {
                    let Fact::Lt(FactOperand::Val(n)) = x else { continue };
                    let Some(snap) = snapshot_of(f, *n, a_root, def, env) else { continue };
                    verdict = match snap {
                        Some(d) if is_arr && env.stale(d, here, &key) => Some(("F-6", "the length snapshot may be stale: the array can be resized between the snapshot and here")),
                        _ => None,
                    };
                    if verdict.is_none() {
                        break;
                    }
                }
            }
            if let Some((rule, why)) = verdict {
                bad.push((rule, format!("block `{}`: fact `{}` of `refine %{}` is not justified: {why}", f.blocks[bi].label, text(fact), f.value(val).name)));
            }
        }
        for (r, m) in bad {
            self.er(r, m);
        }
    }

    /// F-6 at every use of an array fact: an operand that carries `inbounds(a)` and is the index of an access to the
    /// same array (a `refine` seen through) must not be stale there. The backend omits the bounds test in exactly
    /// these accesses (`erase.rs`), so this is the check that makes the omission safe.
    fn check_bounds_use(&mut self, f: &Func, bi: usize, ii: usize, op: &Op, def: &[(usize, i64)], env: &FactEnv) {
        let uses: Vec<(ValueId, ValueId)> = match op {
            Op::ArrayGet { arr, idx } | Op::ArraySet { arr, idx, .. } => vec![(*arr, *idx)],
            Op::StrByte { s, idx } => vec![(*s, *idx)],
            Op::AssertFact { val, facts } => facts.0.iter().filter_map(|x| if let Fact::InBounds(a) = x { Some((*a, *val)) } else { None }).collect(),
            _ => Vec::new(),
        };
        for (arr, idx) in uses {
            let Ty::Refined(_, fs) = f.ty(idx) else { continue };
            let ar = bounds::root(&env.roots, arr);
            for x in &fs.0 {
                let Fact::InBounds(a2) = x else { continue };
                if bounds::root(&env.roots, *a2) != ar || !matches!(f.ty(arr).base(), Ty::Array(_)) {
                    continue;
                }
                if env.stale(def[idx.0 as usize], (bi, ii as i64), &bounds::array_key(f.ty(arr))) {
                    self.er("F-6", format!("block `{}`: use of the `inbounds` fact of %{} on an access to the same array may be stale (a resize can happen since the fact was established)", f.blocks[bi].label, f.value(idx).name));
                }
            }
        }
    }

    fn check_args(&mut self, f: &Func, ctx: &str, params: &[Ty], args: &[ValueId]) {
        if params.len() != args.len() {
            self.e(format!(
                "{ctx}: expected {} arguments, found {}",
                params.len(),
                args.len()
            ));
            return;
        }
        for (i, (p, a)) in params.iter().zip(args).enumerate() {
            // V-TYPE-3: `T!{F}` is accepted where `T` or a weaker `T!{G}` is required; a constant that satisfies the
            // facts is accepted where a refined type is required (J0)
            if f.ty(*a).is_subtype_of(p) {
                continue;
            }
            if let Ty::Refined(base, fs) = p {
                let ok = f.ty(*a) == &**base && self.consts.get(a).is_some_and(|c| fs.0.iter().all(|x| const_satisfies(*c, x)));
                if !ok {
                    self.er(
                        "V-TYPE-3",
                        format!(
                            "{ctx}: argument {} has type `{}`, which does not carry the facts of `{}` (a constant must satisfy them)",
                            i + 1,
                            crate::print::ty_text(f.ty(*a)),
                            crate::print::ty_text(p)
                        ),
                    );
                }
                continue;
            }
            self.e(format!(
                "{ctx}: argument {} has type `{}`, expected `{}`",
                i + 1,
                crate::print::ty_text(f.ty(*a)),
                crate::print::ty_text(p)
            ));
        }
    }

    fn check_results(&mut self, f: &Func, ctx: &str, rets: &[Ty], results: &[ValueId]) {
        let got: Vec<&Ty> = results.iter().map(|r| f.ty(*r)).collect();
        let want: Vec<&Ty> = rets.iter().collect();
        if got != want {
            self.e(format!(
                "{ctx}: result types do not match the callee ({} declared, {} bound)",
                want.len(),
                got.len()
            ));
        }
    }

    fn lookup_fields(&mut self, ty: &str, variant: Option<&str>) -> Option<&'a [Field]> {
        let m: &'a Module = self.m;
        let Some(d) = m.type_decl(ty) else {
            self.e(format!("unknown type `{ty}`"));
            return None;
        };
        match (&d.kind, variant) {
            (TypeKind::Struct { fields }, None) => Some(fields.as_slice()),
            (TypeKind::Closure { captures }, None) => Some(captures.as_slice()),
            (TypeKind::Union { variants }, Some(v)) => {
                if let Some(x) = variants.iter().find(|x| x.name == v) {
                    Some(x.fields.as_slice())
                } else {
                    self.e(format!("`{ty}` has no variant `{v}`"));
                    None
                }
            }
            (TypeKind::Union { .. }, None) => {
                self.e(format!(
                    "`{ty}` is a union: name a variant (`{ty}::Variant`)"
                ));
                None
            }
            (_, Some(_)) => {
                self.e(format!("`{ty}` is not a union"));
                None
            }
        }
    }

    fn find_field(&mut self, fs: &'a [Field], name: &str) -> Option<&'a Field> {
        self.field_ix
            .entry(fs.as_ptr() as usize)
            .or_insert_with(|| {
                let mut ix = HashMap::with_capacity(fs.len());
                for x in fs {
                    ix.entry(x.name.as_str()).or_insert(x);
                }
                ix
            })
            .get(name)
            .copied()
    }

    fn inst(&mut self, f: &Func, b: &Block, inst: &Inst) {
        let ctx = format!("block `{}`", b.label);
        // the type an operation sees: facts are erased (a refined value is a value of its base type), except where the
        // rules about facts look at the type itself (`refine`, `assert.fact`, V-TYPE-3)
        let ty = |v: &ValueId| f.ty(*v).base().clone();
        let res = &inst.results;
        let tt = crate::print::ty_text;
        // C-1: a capability value is defined only by a call that returns it, a field, global or array element of
        // capability type, `select` of two caps or `cap.none` (parameters and block parameters are not instructions).
        // A list of what may produce one, so that an operation added later cannot leak a handle.
        if res.iter().any(|r| matches!(ty(r), Ty::Cap(_)))
            && !matches!(
                inst.op,
                Op::Call { .. }
                    | Op::CallClosure { .. }
                    | Op::GetField { .. }
                    | Op::GlobalGet { .. }
                    | Op::ArrayGet { .. }
                    | Op::ArrayPop { .. }
                    | Op::Select { .. }
                    | Op::CapNone
            )
        {
            self.e(format!("{ctx}: C-1: this instruction cannot produce a capability handle"));
        }
        macro_rules! want_results {
            ($n:expr) => {
                if res.len() != $n {
                    self.e(format!(
                        "{ctx}: this instruction defines {} result(s), found {}",
                        $n,
                        res.len()
                    ));
                    return;
                }
            };
        }
        match &inst.op {
            Op::Const(c) => {
                want_results!(1);
                let rt = ty(&res[0]);
                if !rt.is_scalar() || !const_matches(c, &rt) {
                    self.e(format!("{ctx}: constant does not fit type `{}`", tt(&rt)));
                }
            }
            Op::Null => {
                want_results!(1);
                if !matches!(ty(&res[0]), Ty::Opt(_)) {
                    self.e(format!("{ctx}: `null` needs a nullable result type (a declaration placeholder is `uninit`)"));
                }
            }
            Op::Uninit => {
                want_results!(1);
                if !matches!(ty(&res[0]), Ty::Ref(_) | Ty::Fn(_)) {
                    self.e(format!("{ctx}: `uninit` needs a non-null `ref` or `fn` result type"));
                }
            }
            Op::Bin { op, ovf, a, b: bb } => {
                want_results!(1);
                let (ta, tb, tr) = (ty(a), ty(bb), ty(&res[0]));
                if ta != tb || ta != tr {
                    self.e(format!(
                        "{ctx}: {op:?} needs equal operand and result types"
                    ));
                    return;
                }
                let is_ptr = ta == Ty::Ptr;
                let ok = match op {
                    BinOp::Add | BinOp::Sub if is_ptr => true,
                    BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div => ta.is_numeric(),
                    BinOp::Rem | BinOp::Shl | BinOp::Shr => ta.is_int(),
                    BinOp::And | BinOp::Or | BinOp::Xor => ta.is_int() || ta == Ty::Bool,
                    BinOp::Min | BinOp::Max => ta.is_float(),
                };
                if !ok {
                    self.e(format!("{ctx}: {:?} is not defined for `{}`", op, tt(&ta)));
                }
                let mode_ok = match ovf {
                    Ovf::Trap => true,
                    Ovf::Wrap => {
                        (ta.is_int() || is_ptr)
                            && !matches!(op, BinOp::And | BinOp::Or | BinOp::Xor)
                    }
                    Ovf::Sat => ta.is_int() && matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul),
                };
                if !mode_ok {
                    self.e(format!(
                        "{ctx}: overflow mode {:?} is not allowed for {:?} on `{}`",
                        ovf,
                        op,
                        tt(&ta)
                    ));
                }
            }
            Op::Un { op, ovf, a } => {
                want_results!(1);
                let (ta, tr) = (ty(a), ty(&res[0]));
                if ta != tr {
                    self.e(format!(
                        "{ctx}: {op:?} needs equal operand and result types"
                    ));
                }
                let ok = match op {
                    UnOp::Neg => ta.is_numeric(),
                    UnOp::Not => ta.is_int() || ta == Ty::Bool,
                    UnOp::Abs
                    | UnOp::Sqrt
                    | UnOp::Floor
                    | UnOp::Ceil
                    | UnOp::Trunc
                    | UnOp::Nearest => ta.is_float(),
                    UnOp::Clz | UnOp::Ctz | UnOp::Popcnt => ta.is_int(),
                };
                if !ok {
                    self.e(format!("{ctx}: {:?} is not defined for `{}`", op, tt(&ta)));
                }
                if *ovf != Ovf::Trap && !(*op == UnOp::Neg && *ovf == Ovf::Wrap && ta.is_int()) {
                    self.e(format!(
                        "{ctx}: overflow mode {ovf:?} is not allowed for {op:?}"
                    ));
                }
            }
            Op::Cmp { op, a, b: bb } => {
                want_results!(1);
                let (ta, tb) = (ty(a), ty(bb));
                if ta != tb || ty(&res[0]) != Ty::Bool {
                    self.e(format!(
                        "{ctx}: comparison needs equal operand types and a bool result"
                    ));
                }
                let ordering = !matches!(op, CmpOp::Eq | CmpOp::Ne);
                if ordering && !(ta.is_numeric() || ta == Ty::Ptr) {
                    self.e(format!(
                        "{ctx}: ordering comparison on non-numeric `{}`",
                        tt(&ta)
                    ));
                }
            }
            Op::Conv { ovf, a } => {
                want_results!(1);
                let (from, to) = (ty(a), ty(&res[0]));
                if !from.is_numeric() || !to.is_numeric() || from == to {
                    self.e(format!(
                        "{ctx}: `conv` needs two different numeric types, found `{}` -> `{}`",
                        tt(&from),
                        tt(&to)
                    ));
                    return;
                }
                let ok = match ovf {
                    Ovf::Trap => true,
                    Ovf::Wrap => from.is_int() && to.is_int(),
                    Ovf::Sat => to.is_int(),
                };
                if !ok {
                    self.e(format!(
                        "{ctx}: conversion mode {:?} is not allowed from `{}` to `{}`",
                        ovf,
                        tt(&from),
                        tt(&to)
                    ));
                }
            }
            Op::Bitcast { a } => {
                want_results!(1);
                let (from, to) = (ty(a), ty(&res[0]));
                let int32 = |t: &Ty| matches!(t, Ty::I32 | Ty::U32);
                let ptr_cast = (from == Ty::Ptr && int32(&to)) || (to == Ty::Ptr && int32(&from));
                let num_cast = from.is_numeric()
                    && to.is_numeric()
                    && from.bits() == to.bits()
                    && from.is_float() != to.is_float();
                let ok = num_cast || (ptr_cast && self.opts.allow_raw_memory);
                if !ok {
                    self.e(format!(
                        "{ctx}: bitcast between `{}` and `{}` is not allowed",
                        tt(&from),
                        tt(&to)
                    ));
                }
            }
            Op::Select { cond, a, b: bb } => {
                want_results!(1);
                let t = ty(a);
                if ty(cond) != Ty::Bool || ty(bb) != t || ty(&res[0]) != t || !t.is_flat() {
                    self.e(format!(
                        "{ctx}: V-OP-SELECT: select needs a bool condition and two equal scalar (or same-interface capability) operands"
                    ));
                }
            }
            Op::ArrayGetNb { .. } | Op::ArraySetNb { .. } | Op::StrByteNb { .. } => {
                self.er("F-7", format!("{ctx}: an unchecked access is made by the backend only; a module cannot contain one"));
            }
            Op::CapNone => {
                want_results!(1);
                if !matches!(ty(&res[0]), Ty::Cap(_)) {
                    self.e(format!("{ctx}: V-OP-CAPNONE: `cap.none` needs a `cap` result type"));
                }
            }
            Op::Refine { val, facts } => {
                want_results!(1);
                let want = Ty::Refined(Box::new(ty(val)), facts.clone());
                if *f.ty(res[0]) != want {
                    self.e(format!(
                        "{ctx}: V-OP-REFINE: the result type must be `{}` (the base type of the operand with exactly the new facts)",
                        crate::print::ty_text(&want)
                    ));
                }
                // the justification of every fact (F-1, F-2, F-4) is checked once the dominators exist (`check_refine`)
            }
            Op::AssertFact { val, facts } => {
                want_results!(0);
                if !self.m.has_attr("check_facts") {
                    self.e(format!("{ctx}: V-OP-ASSERT: `assert.fact` needs the module attribute `#check_facts`"));
                }
                match f.ty(*val) {
                    Ty::Refined(_, have) if facts.0.iter().all(|x| have.0.contains(x)) => {}
                    _ => self.e(format!("{ctx}: V-OP-ASSERT: the operand must be a refined value that carries these facts")),
                }
            }
            Op::Alloc(tr) => {
                want_results!(1);
                if self.lookup_fields(&tr.ty, tr.variant.as_deref()).is_some()
                    && ty(&res[0]) != Ty::Ref(tr.ty.clone())
                {
                    self.e(format!("{ctx}: alloc result must be `ref {}`", tr.ty));
                }
            }
            Op::GetField { field, obj } => {
                want_results!(1);
                if ty(obj) != Ty::Ref(field.ty.clone()) {
                    self.e(format!(
                        "{ctx}: getfield on a value of type `{}`, expected `ref {}`",
                        tt(&ty(obj)),
                        field.ty
                    ));
                }
                if let Some(fs) = self.lookup_fields(&field.ty, field.variant.as_deref()) {
                    match self.find_field(fs, &field.field) {
                        Some(x) if x.ty == ty(&res[0]) => {}
                        Some(x) => self.e(format!(
                            "{ctx}: field `{}` has type `{}`, result is `{}`",
                            x.name,
                            tt(&x.ty),
                            tt(&ty(&res[0]))
                        )),
                        None => self.e(format!(
                            "{ctx}: no field `{}` in `{}`",
                            field.field, field.ty
                        )),
                    }
                }
            }
            Op::SetField {
                field, obj, val, ..
            } => {
                want_results!(0);
                if ty(obj) != Ty::Ref(field.ty.clone()) {
                    self.e(format!(
                        "{ctx}: setfield on a value of type `{}`, expected `ref {}`",
                        tt(&ty(obj)),
                        field.ty
                    ));
                }
                if let Some(fs) = self.lookup_fields(&field.ty, field.variant.as_deref()) {
                    match self.find_field(fs, &field.field) {
                        Some(x) if x.ty == ty(val) => {}
                        Some(x) => self.e(format!(
                            "{ctx}: field `{}` has type `{}`, stored value is `{}`",
                            x.name,
                            tt(&x.ty),
                            tt(&ty(val))
                        )),
                        None => self.e(format!(
                            "{ctx}: no field `{}` in `{}`",
                            field.field, field.ty
                        )),
                    }
                }
            }
            Op::Tag { obj } => {
                want_results!(1);
                let is_union = matches!(ty(obj), Ty::Ref(ref n) if matches!(self.m.type_decl(n).map(|d| &d.kind), Some(TypeKind::Union { .. })));
                if !is_union || ty(&res[0]) != Ty::U32 {
                    self.e(format!(
                        "{ctx}: `tag` needs a union reference and yields u32"
                    ));
                }
            }
            Op::IsUnique { obj } => {
                want_results!(1);
                if !ty(obj).is_managed() || matches!(ty(obj), Ty::Opt(_)) || ty(&res[0]) != Ty::Bool
                {
                    self.e(format!(
                        "{ctx}: `is_unique` needs a non-null managed reference and yields bool"
                    ));
                }
            }
            Op::Clone { obj } => {
                want_results!(1);
                let t = ty(obj);
                if !matches!(t, Ty::Ref(_) | Ty::Array(_)) || ty(&res[0]) != t {
                    self.e(format!("{ctx}: `clone` needs a struct/union/array reference and yields the same type"));
                }
            }
            Op::ArrayNew { len } => {
                want_results!(1);
                match ty(&res[0]) {
                    Ty::Array(e) if ty(len) == Ty::I32 => {
                        if e.is_managed() && !matches!(*e, Ty::Opt(_)) {
                            self.e(format!(
                                "{ctx}: array.new zero-fills, so its element type must be a scalar or nullable (build arrays of non-null references with array.push)"
                            ));
                        }
                    }
                    _ => self.e(format!(
                        "{ctx}: array.new needs an i32 length and yields an array"
                    )),
                }
            }
            Op::ArrayLen { arr } => {
                want_results!(1);
                if !matches!(ty(arr), Ty::Array(_)) || ty(&res[0]) != Ty::I32 {
                    self.e(format!("{ctx}: array.len needs an array and yields i32"));
                }
            }
            Op::ArrayGet { arr, idx } => {
                want_results!(1);
                match ty(arr) {
                    Ty::Array(e) if *e == ty(&res[0]) && ty(idx) == Ty::I32 => {}
                    _ => self.e(format!(
                        "{ctx}: array.get needs an array, an i32 index and yields the element type"
                    )),
                }
            }
            Op::ArraySet { arr, idx, val } => {
                want_results!(0);
                match ty(arr) {
                    Ty::Array(e) if *e == ty(val) && ty(idx) == Ty::I32 => {}
                    _ => self.e(format!(
                        "{ctx}: array.set needs an array, an i32 index and an element value"
                    )),
                }
            }
            Op::ArrayPush { arr, val } => {
                want_results!(0);
                match ty(arr) {
                    Ty::Array(e) if *e == ty(val) => {}
                    _ => self.e(format!(
                        "{ctx}: array.push needs an array and an element value"
                    )),
                }
            }
            Op::StrConst { data } => {
                want_results!(1);
                match self.m.data.iter().find(|d| &d.name == data) {
                    None => self.e(format!("{ctx}: unknown data @{data}")),
                    Some(d) if d.raw => self.e(format!("{ctx}: @{data} is a blob, not a string")),
                    Some(_) => {}
                }
                if ty(&res[0]) != Ty::Str {
                    self.e(format!("{ctx}: str.const yields str"));
                }
            }
            Op::ArrayConst { data } => {
                want_results!(1);
                let rt = ty(&res[0]);
                let esz = match &rt {
                    Ty::Array(e) => match &**e {
                        Ty::Bool | Ty::I8 | Ty::U8 => Some(1usize),
                        Ty::I16 | Ty::U16 => Some(2),
                        Ty::I32 | Ty::U32 | Ty::F32 => Some(4),
                        Ty::I64 | Ty::U64 | Ty::F64 => Some(8),
                        _ => None,
                    },
                    _ => None,
                };
                let Some(esz) = esz else {
                    self.e(format!("{ctx}: array.const yields an array of a scalar element type"));
                    return;
                };
                match self.m.data.iter().find(|d| &d.name == data) {
                    Some(d) if d.raw => {
                        let b = d.bytes();
                        if b.len() % esz != 0 || b.len() / esz > i32::MAX as usize {
                            self.e(format!("{ctx}: blob @{data} is not a whole number of {esz}-byte elements"));
                        } else if rt == Ty::Array(Box::new(Ty::Bool)) && b.iter().any(|x| *x > 1) {
                            self.e(format!("{ctx}: blob @{data} holds a bool byte other than 0 or 1"));
                        }
                    }
                    Some(_) => self.e(format!("{ctx}: @{data} is a string, not a blob")),
                    None => self.e(format!("{ctx}: unknown blob @{data}")),
                }
            }
            Op::StrLen { s } => {
                want_results!(1);
                if ty(s) != Ty::Str || ty(&res[0]) != Ty::I32 {
                    self.e(format!("{ctx}: str.len needs a str and yields i32"));
                }
            }
            Op::StrFromUtf8 { bytes, len } => {
                want_results!(1);
                if ty(bytes) != Ty::Array(Box::new(Ty::U8))
                    || ty(len) != Ty::I32
                    || ty(&res[0]) != Ty::Str
                {
                    self.e(format!(
                        "{ctx}: str.from_utf8 needs a [u8] and an i32 length and yields str"
                    ));
                }
            }
            Op::StrConcat { a, b } => {
                want_results!(1);
                if ty(a) != Ty::Str || ty(b) != Ty::Str || ty(&res[0]) != Ty::Str {
                    self.e(format!("{ctx}: str.concat needs two str and yields str"));
                }
            }
            Op::StrEq { a, b } => {
                want_results!(1);
                if ty(a) != Ty::Str || ty(b) != Ty::Str || ty(&res[0]) != Ty::Bool {
                    self.e(format!("{ctx}: str.eq needs two str and yields bool"));
                }
            }
            Op::StrCmp { a, b } => {
                want_results!(1);
                if ty(a) != Ty::Str || ty(b) != Ty::Str || ty(&res[0]) != Ty::I32 {
                    self.e(format!("{ctx}: str.cmp needs two str and yields i32"));
                }
            }
            Op::StrSlice { s, lo, hi } => {
                want_results!(1);
                if ty(s) != Ty::Str || ty(lo) != Ty::I32 || ty(hi) != Ty::I32 || ty(&res[0]) != Ty::Str {
                    self.e(format!("{ctx}: str.slice needs a str and two i32 offsets and yields str"));
                }
            }
            Op::StrByte { s, idx } => {
                want_results!(1);
                if ty(s) != Ty::Str || ty(idx) != Ty::I32 || ty(&res[0]) != Ty::U8 {
                    self.e(format!("{ctx}: str.byte needs a str and an i32 index and yields u8"));
                }
            }
            Op::StrFromF64 { x } => {
                want_results!(1);
                if ty(x) != Ty::F64 || ty(&res[0]) != Ty::Str {
                    self.e(format!("{ctx}: str.from_f64 needs an f64 and yields str"));
                }
            }
            Op::StrFromF32 { x } => {
                want_results!(1);
                if ty(x) != Ty::F32 || ty(&res[0]) != Ty::Str {
                    self.e(format!("{ctx}: str.from_f32 needs an f32 and yields str"));
                }
            }
            Op::ArrayEmpty => {
                want_results!(1);
                if !matches!(ty(&res[0]), Ty::Array(_)) {
                    self.e(format!("{ctx}: array.empty yields an array"));
                }
            }
            Op::ArrayPop { arr } => {
                want_results!(1);
                match ty(arr) {
                    Ty::Array(e) if *e == ty(&res[0]) => {}
                    _ => self.e(format!(
                        "{ctx}: array.pop needs an array and yields the element type"
                    )),
                }
            }
            Op::IsNull { val } => {
                want_results!(1);
                if !matches!(ty(val), Ty::Opt(_)) || ty(&res[0]) != Ty::Bool {
                    self.e(format!(
                        "{ctx}: is_null needs a nullable value and yields bool"
                    ));
                }
            }
            Op::Opt { val } => {
                want_results!(1);
                if ty(&res[0]) != Ty::Opt(Box::new(ty(val))) {
                    self.e(format!(
                        "{ctx}: `opt` result must be the nullable form of its operand"
                    ));
                }
            }
            Op::Unopt { val } => {
                want_results!(1);
                match ty(val) {
                    Ty::Opt(inner) if *inner == ty(&res[0]) => {}
                    _ => self.e(format!(
                        "{ctx}: `unopt` needs a nullable value and yields its inner type"
                    )),
                }
            }
            Op::ClosureNew {
                env,
                func,
                captures,
            } => {
                want_results!(1);
                let Some(d) = self.m.type_decl(env) else {
                    self.e(format!("{ctx}: unknown env type `{env}`"));
                    return;
                };
                let TypeKind::Closure { captures: caps } = &d.kind else {
                    self.e(format!("{ctx}: `{env}` is not a closure environment type"));
                    return;
                };
                let caps = caps.clone();
                let Some(target) = self.m.func(func) else {
                    self.e(format!("{ctx}: unknown function @{func}"));
                    return;
                };
                if target.params.iter().any(|p| p.own) {
                    self.e(format!("{ctx}: @{func} is used as a closure body and must not have `own` parameters"));
                }
                let tsig = target.sig();
                if tsig.rets.len() > 1 || tsig.params.first() != Some(&Ty::Ref(env.clone())) {
                    self.e(format!(
                        "{ctx}: @{func} must take `ref {env}` first and return at most one value"
                    ));
                    return;
                }
                let expected = Ty::Fn(Box::new(Sig {
                    params: tsig.params[1..].to_vec(),
                    rets: tsig.rets.clone(),
                }));
                if ty(&res[0]) != expected {
                    self.e(format!(
                        "{ctx}: closure.new result must be `{}`",
                        tt(&expected)
                    ));
                }
                let cap_tys: Vec<Ty> = caps.iter().map(|c| c.ty.clone()).collect();
                self.check_args(
                    f,
                    &format!("{ctx}: closure.new captures"),
                    &cap_tys,
                    captures,
                );
            }
            Op::Call { callee, args } => {
                let Some((sig, _)) = self.sig_of(callee) else {
                    self.e(format!("{ctx}: unknown callee @{callee}"));
                    return;
                };
                self.check_args(f, &format!("{ctx}: call @{callee}"), &sig.params, args);
                self.check_results(f, &format!("{ctx}: call @{callee}"), &sig.rets, res);
            }
            Op::CallClosure { callee, args } => match ty(callee) {
                Ty::Fn(sig) => {
                    self.check_args(f, &format!("{ctx}: call_closure"), &sig.params, args);
                    self.check_results(f, &format!("{ctx}: call_closure"), &sig.rets, res);
                }
                other => self.e(format!("{ctx}: call_closure on `{}`", tt(&other))),
            },
            Op::Intrinsic { name, args } => {
                if !self.opts.allow_raw_memory {
                    self.e(format!(
                        "{ctx}: `intrinsic` is only allowed in trusted raw-memory modules"
                    ));
                }
                match oxiscript_abi::exports::find(name) {
                    Some(spec) if matches!(spec.kind, oxiscript_abi::exports::ExportKind::Func) => {
                        let got: Vec<WasmTy> = args.iter().map(|a| wasm_class(f.ty(*a).base())).collect();
                        if got != spec.params {
                            self.e(format!("{ctx}: intrinsic {name}: operand types do not match the ABI signature"));
                        }
                        let got: Vec<WasmTy> = res.iter().map(|r| wasm_class(f.ty(*r).base())).collect();
                        if got != spec.results {
                            self.e(format!("{ctx}: intrinsic {name}: result types do not match the ABI signature"));
                        }
                    }
                    _ => self.e(format!(
                        "{ctx}: `{name}` is not a runtime function of the ABI"
                    )),
                }
            }
            Op::Retain { val } | Op::Release { val } => {
                want_results!(0);
                if !ty(val).is_managed() {
                    self.e(format!(
                        "{ctx}: retain/release need a managed reference, found `{}`",
                        tt(&ty(val))
                    ));
                }
            }
            Op::GlobalGet { name } => {
                want_results!(1);
                match self.m.global(name) {
                    Some(g) if g.ty == ty(&res[0]) => {}
                    Some(_) => self.e(format!("{ctx}: global.get @{name}: result type mismatch")),
                    None => self.e(format!("{ctx}: unknown global @{name}")),
                }
            }
            Op::GlobalSet { name, val } => {
                want_results!(0);
                match self.m.global(name) {
                    Some(g) if g.ty == ty(val) => {}
                    Some(_) => self.e(format!("{ctx}: global.set @{name}: value type mismatch")),
                    None => self.e(format!("{ctx}: unknown global @{name}")),
                }
            }
            Op::Load { ptr, .. } => {
                want_results!(1);
                if !self.opts.allow_raw_memory {
                    self.e(format!(
                        "{ctx}: `load` is only allowed in trusted raw-memory modules"
                    ));
                }
                if ty(ptr) != Ty::Ptr || !ty(&res[0]).is_scalar() {
                    self.e(format!("{ctx}: load needs a ptr and yields a scalar"));
                }
            }
            Op::Store { ptr, val, .. } => {
                want_results!(0);
                if !self.opts.allow_raw_memory {
                    self.e(format!(
                        "{ctx}: `store` is only allowed in trusted raw-memory modules"
                    ));
                }
                if ty(ptr) != Ty::Ptr || !ty(val).is_scalar() {
                    self.e(format!("{ctx}: store needs a ptr and a scalar value"));
                }
            }
        }
    }

    fn terminator(&mut self, f: &Func, b: &Block) {
        let ctx = format!("block `{}`", b.label);
        let n = f.blocks.len();
        for t in b.term.targets() {
            if (t.block.0 as usize) >= n {
                continue; // reported earlier
            }
            let dest = f.block(t.block);
            let want: Vec<Ty> = dest.params.iter().map(|p| f.ty(*p).clone()).collect();
            self.check_args(
                f,
                &format!("{ctx}: branch to `{}`", dest.label),
                &want,
                &t.args,
            );
        }
        match &b.term {
            Terminator::BrIf { cond, .. } => {
                if f.ty(*cond) != &Ty::Bool {
                    self.e(format!("{ctx}: br_if condition must be bool"));
                }
            }
            Terminator::Switch { value, cases, .. } => {
                if !f.ty(*value).base().is_int() {
                    self.e(format!("{ctx}: switch value must be an integer"));
                }
                let mut seen = HashSet::new();
                for (k, _) in cases {
                    if !seen.insert(*k) {
                        self.e(format!("{ctx}: duplicate switch case {k}"));
                    }
                    if !int_fits(f.ty(*value).base(), i128::from(*k)) {
                        self.e(format!(
                            "{ctx}: switch case {k} does not fit the scrutinee type"
                        ));
                    }
                }
            }
            Terminator::Await { .. } => {
                self.e(format!("{ctx}: V-ASYNC-1: `await` exists only in the pre-split form, which the split removes"));
            }
            Terminator::Ret(vs) => {
                let got: Vec<&Ty> = vs.iter().map(|v| f.ty(*v)).collect();
                let want: Vec<&Ty> = f.rets.iter().collect();
                if got.len() != want.len() || !got.iter().zip(&want).all(|(g, w)| g.is_subtype_of(w)) {
                    self.e(format!(
                        "{ctx}: ret does not match the function's result types"
                    ));
                }
            }
            _ => {}
        }
    }
}

/// `host:<name>@<version>`: the form of an import module and of a `cap` type.
pub(crate) fn valid_interface(m: &str) -> bool {
    m.strip_prefix("host:")
        .and_then(|r| r.rsplit_once('@'))
        .is_some_and(|(n, v)| {
            !n.is_empty()
                && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !v.is_empty()
                && v.bytes().all(|b| b.is_ascii_digit())
                && !v.starts_with('0')
                && v.parse::<u32>().is_ok()
        })
}

/// Does the integer constant `c` satisfy an integer fact with a constant operand (J0)?
pub(crate) fn const_satisfies(c: i128, fact: &Fact) -> bool {
    match fact {
        Fact::Lt(FactOperand::Int(k)) => c < *k,
        Fact::Le(FactOperand::Int(k)) => c <= *k,
        Fact::Gt(FactOperand::Int(k)) => c > *k,
        Fact::Ge(FactOperand::Int(k)) => c >= *k,
        Fact::Ne(FactOperand::Int(k)) => c != *k,
        _ => false,
    }
}

/// What the single predecessor edge of a block says (J1): a comparison of two integers, or a null test, true on the
/// `then` edge (`taken`) or the `els` edge.
pub(crate) enum Guard {
    Cmp { op: CmpOp, a: ValueId, b: ValueId, taken: bool },
    IsNull { val: ValueId, taken: bool },
}

/// The guard of block `bi`: the block has exactly one predecessor edge (a `br_if` with both targets in the block is two
/// edges), and that edge is the `then` or `els` of a `br_if` whose condition is an `is_null` or an integer `cmp`.
/// `n` as a length snapshot of the array or string `a_root`: `Some(None)` for a string (never stale), `Some(Some(def))`
/// for an array (the definition to test for staleness), `None` when `n` is no snapshot of `a_root` (J3 b). `n` may be
/// refined with `le(m)` for such a snapshot `m`.
#[allow(clippy::option_option)]
fn snapshot_of(f: &Func, n: ValueId, a_root: ValueId, def: &[(usize, i64)], env: &FactEnv) -> Option<Option<(usize, i64)>> {
    let direct = |m: ValueId| -> Option<Option<(usize, i64)>> {
        let (db, di) = *def.get(m.0 as usize)?;
        let inst = f.blocks.get(db)?.insts.get(usize::try_from(di).ok()?)?;
        match &inst.op {
            Op::ArrayLen { arr } if bounds::root(&env.roots, *arr) == a_root => Some(Some((db, di))),
            Op::StrLen { s } if bounds::root(&env.roots, *s) == a_root => Some(None),
            _ => None,
        }
    };
    if let Some(r) = direct(n) {
        return Some(r);
    }
    if let Ty::Refined(_, fs) = f.ty(n) {
        for x in &fs.0 {
            if let Fact::Le(FactOperand::Val(m)) = x {
                if let Some(r) = direct(*m) {
                    return Some(r);
                }
            }
        }
    }
    None
}

/// J3 (c), (d) and transitivity through constants: does `fact` about `val` follow from the facts `avail` of the
/// value, or from the instruction that defines it? `konst` looks up integer constants.
fn derived_int(f: &Func, val: ValueId, fact: &Fact, avail: &[Fact], def: &[(usize, i64)], konst: &dyn Fn(ValueId) -> Option<i128>) -> bool {
    let base = f.ty(val).base();
    if !base.is_int() {
        return false;
    }
    // transitivity through constants (spec 6.2 J3 d): exactly these combinations
    let by_const = |avail: &[Fact]| -> bool {
        use FactOperand::Int;
        avail.iter().any(|x| match (x, fact) {
            (Fact::Lt(Int(c1)), Fact::Lt(Int(c2))) | (Fact::Le(Int(c1)), Fact::Le(Int(c2))) => c1 <= c2,
            (Fact::Lt(Int(c1)), Fact::Le(Int(c2))) => *c1 <= *c2 + 1,
            (Fact::Le(Int(c1)), Fact::Lt(Int(c2))) => c1 < c2,
            (Fact::Gt(Int(c1)), Fact::Gt(Int(c2))) | (Fact::Ge(Int(c1)), Fact::Ge(Int(c2))) => c1 >= c2,
            (Fact::Gt(Int(c1)), Fact::Ge(Int(c2))) => c1 + 1 >= *c2,
            (Fact::Ge(Int(c1)), Fact::Gt(Int(c2))) => c1 > c2,
            _ => false,
        })
    };
    if by_const(avail) {
        return true;
    }
    // (c) an unsigned type is `>= 0`
    if matches!(fact, Fact::Ge(FactOperand::Int(c)) if *c <= 0) && !base.is_signed_int() {
        return true;
    }
    // (d) a trap-mode `add x, c` with the constant `c` in 0..=1 of a value that is `>= 0` and below something: `>= 0`
    if matches!(fact, Fact::Ge(FactOperand::Int(c)) if *c <= 0) {
        if let Some((db, di)) = def.get(val.0 as usize).copied() {
            if let Some(Inst { op: Op::Bin { op: BinOp::Add, ovf: Ovf::Trap, a, b }, .. }) = f.blocks.get(db).and_then(|b| usize::try_from(di).ok().and_then(|k| b.insts.get(k))) {
                return crate::bounds::carries_nonneg(f.ty(*a)) && crate::bounds::no_overflow_add(f, *a, *b, konst);
            }
        }
    }
    false
}

pub(crate) fn edge_guard(f: &Func, bi: usize, preds: &[Vec<usize>], def: &[(usize, i64)]) -> Option<Guard> {
    if bi == 0 || preds.get(bi)?.len() != 1 {
        return None;
    }
    let p = preds[bi][0];
    let Terminator::BrIf { cond, then, .. } = &f.blocks.get(p)?.term else { return None };
    let taken = then.block.0 as usize == bi;
    let (db, di) = *def.get(cond.0 as usize)?;
    let inst = f.blocks.get(db)?.insts.get(usize::try_from(di).ok()?)?;
    match &inst.op {
        Op::IsNull { val } => Some(Guard::IsNull { val: *val, taken }),
        Op::Cmp { op, a, b } if f.ty(*a).base().is_int() => Some(Guard::Cmp { op: *op, a: *a, b: *b, taken }),
        // `x !== null` is `not(is_null x)`: the same guard with the edges swapped (exactly one `not`, directly over an
        // `is_null`; a `not` over anything else, or two of them, give no guard)
        Op::Un { op: UnOp::Not, a, .. } => {
            let (db, di) = *def.get(a.0 as usize)?;
            match &f.blocks.get(db)?.insts.get(usize::try_from(di).ok()?)?.op {
                Op::IsNull { val } => Some(Guard::IsNull { val: *val, taken: !taken }),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Does the edge guard give `fact` about `val` (F-2)? `konst` looks up an integer constant by value.
pub(crate) fn guard_gives(g: &Guard, val: ValueId, fact: &Fact, konst: &dyn Fn(ValueId) -> Option<i128>) -> bool {
    match g {
        Guard::IsNull { val: x, taken } => *x == val && !*taken && matches!(fact, Fact::NonNull),
        Guard::Cmp { op, a, b, taken } => {
            // integers only (a negated comparison is not the opposite one for NaN)
            let r = if *taken {
                *op
            } else {
                match op {
                    CmpOp::Eq => CmpOp::Ne,
                    CmpOp::Ne => CmpOp::Eq,
                    CmpOp::Lt => CmpOp::Ge,
                    CmpOp::Le => CmpOp::Gt,
                    CmpOp::Gt => CmpOp::Le,
                    CmpOp::Ge => CmpOp::Lt,
                }
            };
            let mirror = match r {
                CmpOp::Lt => CmpOp::Gt,
                CmpOp::Le => CmpOp::Ge,
                CmpOp::Gt => CmpOp::Lt,
                CmpOp::Ge => CmpOp::Le,
                o => o,
            };
            let (kind, operand) = match fact {
                Fact::Lt(o) => (CmpOp::Lt, o),
                Fact::Le(o) => (CmpOp::Le, o),
                Fact::Gt(o) => (CmpOp::Gt, o),
                Fact::Ge(o) => (CmpOp::Ge, o),
                Fact::Ne(o) => (CmpOp::Ne, o),
                _ => return false,
            };
            // `rel` (a relation between `val` and `other`) implies the relation `kind`
            let implies = |rel: CmpOp| match (rel, kind) {
                (x, y) if x == y => true,
                (CmpOp::Lt | CmpOp::Gt, CmpOp::Ne) => true,
                (CmpOp::Lt | CmpOp::Eq, CmpOp::Le) => true,
                (CmpOp::Gt | CmpOp::Eq, CmpOp::Ge) => true,
                _ => false,
            };
            let names = |other: ValueId| match operand {
                FactOperand::Val(v) => *v == other,
                FactOperand::Int(k) => konst(other) == Some(*k),
            };
            (*a == val && implies(r) && names(*b)) || (*b == val && implies(mirror) && names(*a))
        }
    }
}

fn const_matches(c: &Const, t: &Ty) -> bool {
    match (c, t) {
        (Const::Bool(_), Ty::Bool) => true,
        (Const::Int(v), t) if t.is_int() || *t == Ty::Ptr => int_fits(t, *v),
        (Const::F32(_), Ty::F32) | (Const::F64(_), Ty::F64) => true,
        _ => false,
    }
}

#[derive(Clone, Copy)]
enum TypeLimit {
    Ok,
    TooDeep,
    TooLarge,
}

/// Bounded-recursion depth and node-count check (at most `MAX_TYPE_DEPTH + 1` frames and `MAX_TYPE_NODES` steps).
fn type_complexity(t: &Ty, d: u32, budget: &mut usize) -> TypeLimit {
    if d > MAX_TYPE_DEPTH {
        return TypeLimit::TooDeep;
    }
    if *budget == 0 {
        return TypeLimit::TooLarge;
    }
    *budget -= 1;
    match t {
        Ty::Array(e) | Ty::Opt(e) | Ty::Refined(e, _) => type_complexity(e, d + 1, budget),
        Ty::Fn(s) => {
            for x in s.params.iter().chain(s.rets.iter()) {
                match type_complexity(x, d + 1, budget) {
                    TypeLimit::Ok => {}
                    err => return err,
                }
            }
            TypeLimit::Ok
        }
        _ => TypeLimit::Ok,
    }
}

/// `[A-Za-z0-9_.]+`: value, symbol and attribute names (what the text lexer reads after `%`, `@`, `#`).
fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
}

/// `[A-Za-z_][A-Za-z0-9_.]*`: type names and block labels.
fn valid_ident(s: &str) -> bool {
    valid_name(s) && s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
}

/// Field and variant names: identifiers without dots (type names may contain dots, so the last dot splits `Type.field`).
fn valid_field_name(s: &str) -> bool {
    valid_ident(s) && !s.contains('.')
}
