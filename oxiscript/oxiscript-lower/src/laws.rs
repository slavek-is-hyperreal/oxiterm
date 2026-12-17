//! Property-test lowering for `law` declarations (stage 8.S4a, `oxi test`).
//!
//! Compiles every testable `law` in the entry module into an ABI-conforming
//! `@host`-style Wasm export `__law_<index>(bytes: u8[]) -> i32` where:
//! * `0` = `when` precondition was false (case discarded);
//! * `1` = law body evaluated to `true` (passed);
//! * `2` = law body evaluated to `false` (counterexample found);
//! * a Wasm trap (overflow, div_by_zero, bounds, out_of_fuel, ...) also fails.
//!
//! Generated parameter values are encoded as a canonical little-endian byte
//! stream on the host and decoded inside Wasm using typed OxiIR decoders,
//! ensuring value semantics, private struct fields, unions, UTF-8 strings,
//! and reference-counting discipline match normal OxiScript execution.

use crate::ctx::{DefAst, Lw};
use crate::driver::{check_diags, convert_wasm, Options};
use crate::fb::{tgt, Fb};
use crate::fx::{Fx, Opnd};
use crate::{Diagnostic, Diagnostics};
use oxiscript_abi::idl::Interface;
use oxiscript_check::{CheckOptions, Checked, DefId, DefKind, Discr, ModuleLoader, NoLoader, Ty, TyKind};
use oxiscript_ir::{
    self as ir, BinOp, CmpOp, Const, FieldRef, Op, Ovf, Terminator, TrapKind, Ty as It, TypeRef,
};
use oxiscript_syntax::visit::Visitor;
use oxiscript_syntax::{LawDecl, NumTy, Span};
use std::collections::{HashMap, HashSet};

/// Index into [`LawTypeTable::defs`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LawTypeId(pub usize);

/// One variant of a discriminated union parameter type.
#[derive(Clone, Debug)]
pub struct LawVariant {
    pub discr: Discr,
    pub fields: Vec<(String, LawTypeId)>,
}

/// Structural description of a parameter type for host-side value generation and shrinking.
#[derive(Clone, Debug)]
pub enum LawTypeNode {
    Bool,
    I8,
    I16,
    I32,
    I64,
    U8,
    U16,
    U32,
    U64,
    F32,
    F64,
    Str,
    Enum {
        name: String,
        repr: NumTy,
        members: Vec<(String, i128)>,
    },
    Nullable(LawTypeId),
    Array(LawTypeId),
    Struct {
        name: String,
        def_id: DefId,
        targs: Vec<Ty>,
        fields: Vec<(String, LawTypeId)>,
    },
    Union {
        name: String,
        def_id: DefId,
        targs: Vec<Ty>,
        discr_field: String,
        variants: Vec<LawVariant>,
    },
}

/// Table of extracted law parameter types (supports recursive unions/arrays by index).
#[derive(Clone, Debug, Default)]
pub struct LawTypeTable {
    pub defs: Vec<LawTypeNode>,
}

/// One parameter of a `law` declaration.
#[derive(Clone, Debug)]
pub struct LawParam {
    pub name: String,
    pub ty_name: String,
    pub ty: LawTypeId,
}

/// Metadata for a single `law` declaration in the entry module.
#[derive(Clone, Debug)]
pub struct LawMeta {
    pub def_id: DefId,
    pub name: String,
    pub span: Span,
    /// Wasm export name (`__law_0`, ...), or `None` if skipped.
    pub export_name: Option<String>,
    /// Reason the law was skipped (generic law or unsupported parameter type).
    pub skip_reason: Option<String>,
    pub params: Vec<LawParam>,
}

/// Compiled test module for all testable laws in an entry module.
#[derive(Clone, Debug)]
pub struct LawsCompiled {
    pub wasm: Vec<u8>,
    pub laws: Vec<LawMeta>,
    pub types: LawTypeTable,
}

/// Check and compile all testable `law` declarations of a single source file.
pub fn compile_laws_source(src: &str, interfaces: &[Interface], opts: &Options) -> Result<LawsCompiled, Diagnostics> {
    compile_laws_program("", src, &mut NoLoader, interfaces, opts)
}

/// Check and compile all testable `law` declarations of an entry module and its imports.
pub fn compile_laws_program(
    entry_name: &str,
    src: &str,
    loader: &mut dyn ModuleLoader,
    interfaces: &[Interface],
    opts: &Options,
) -> Result<LawsCompiled, Diagnostics> {
    let mut ck = oxiscript_check::check_program(
        entry_name,
        src,
        loader,
        &CheckOptions {
            hosts: interfaces.to_vec(),
            rust: opts.rust.clone(),
            inline_rust_unavailable_reason: opts.inline_rust_unavailable_reason.clone(),
            isolates: opts.isolates.clone(),
        },
    );
    if !ck.ok() {
        return Err(check_diags(&ck));
    }

    let law_defs: Vec<DefId> = ck.modules[0]
        .items
        .iter()
        .copied()
        .filter(|d| ck.defs[d.0 as usize].kind == DefKind::Law)
        .collect();

    if law_defs.is_empty() {
        return Ok(LawsCompiled {
            wasm: Vec::new(),
            laws: Vec::new(),
            types: LawTypeTable::default(),
        });
    }

    let srcs = ck.sources.clone();
    let asts: Vec<oxiscript_syntax::Module> = srcs
        .iter()
        .enumerate()
        .map(|(i, s)| oxiscript_syntax::parse(s, oxiscript_syntax::FileId(i as u32)).module)
        .collect();

    let mut ast_laws: HashMap<oxiscript_syntax::NodeId, &LawDecl> = HashMap::new();
    for item in &asts[0].items {
        if let oxiscript_syntax::ItemKind::Law(l) = &item.kind {
            ast_laws.insert(item.id, l);
        }
    }

    let mut extractor = TypeExtractor {
        ck: &mut ck,
        table: LawTypeTable::default(),
        cache: HashMap::new(),
        checked: HashSet::new(),
    };

    let mut laws_meta: Vec<LawMeta> = Vec::with_capacity(law_defs.len());
    let mut runnable: Vec<(usize, DefId, Vec<LawTypeId>)> = Vec::new();

    for (idx, d) in law_defs.iter().copied().enumerate() {
        let info = &extractor.ck.defs[d.0 as usize];
        let name = info.name.clone();
        let span = info.span;
        let node = info.node;
        if !info.tparams.is_empty() {
            laws_meta.push(LawMeta {
                def_id: d,
                name,
                span,
                export_name: None,
                skip_reason: Some("generic laws with type parameters are not yet supported by `oxi test`".into()),
                params: Vec::new(),
            });
            continue;
        }
        let Some(decl) = ast_laws.get(&node).copied() else {
            laws_meta.push(LawMeta {
                def_id: d,
                name,
                span,
                export_name: None,
                skip_reason: Some("missing law AST".into()),
                params: Vec::new(),
            });
            continue;
        };

        let mut params = Vec::with_capacity(decl.params.len());
        let mut param_ids = Vec::with_capacity(decl.params.len());
        let mut skip_reason = None;
        for p in &decl.params {
            let Some(&loc) = extractor.ck.modules[0].binding_local.get(&p.name.id) else {
                skip_reason = Some(format!("missing binding for parameter `{}`", p.name.name));
                break;
            };
            let pty = extractor.ck.modules[0].locals[loc.0 as usize].ty;
            match extractor.extract(pty) {
                Ok(tid) => {
                    param_ids.push(tid);
                    params.push(LawParam {
                        name: p.name.name.clone(),
                        ty_name: show_ty(extractor.ck, pty),
                        ty: tid,
                    });
                }
                Err(why) => {
                    skip_reason = Some(why);
                    break;
                }
            }
        }
        if let Some(reason) = skip_reason {
            laws_meta.push(LawMeta {
                def_id: d,
                name,
                span,
                export_name: None,
                skip_reason: Some(reason),
                params: Vec::new(),
            });
        } else {
            let exp = format!("__law_{idx}");
            laws_meta.push(LawMeta {
                def_id: d,
                name,
                span,
                export_name: Some(exp),
                skip_reason: None,
                params,
            });
            runnable.push((idx, d, param_ids));
        }
    }

    let types = extractor.table;
    if runnable.is_empty() {
        return Ok(LawsCompiled {
            wasm: Vec::new(),
            laws: laws_meta,
            types,
        });
    }

    let mut lw = Lw::new(&mut ck, &asts, interfaces.to_vec(), "laws");
    lw.max_instances = opts.max_instantiations;

    // Module globals initialisation (`init.globals`)
    let init = lw.lower_init();
    lw.out.funcs.push(init);

    // Cursor global for the linear byte-stream decoder
    lw.out.globals.push(ir::Global {
        name: "__law_cursor".into(),
        ty: It::I32,
        init: Some(Const::Int(0)),
    });

    // Ensure primitive decoders + one decoder per used LawTypeId
    let mut dec_ctx = DecoderGen::new(&types);
    dec_ctx.emit_primitives(&mut lw);

    for (idx, d, param_ids) in &runnable {
        let Some(DefAst::Law(decl)) = lw.defast.get(d).copied() else {
            return Err(Diagnostics(vec![Diagnostic::new(
                "OXS-E0700",
                format!("missing AST for law `{}`", laws_meta[*idx].name),
                Some(laws_meta[*idx].span),
            )]));
        };
        let when_sym = decl.when.as_ref().map(|w| {
            let sym = format!("__law_when_{idx}");
            let f = lower_law_when(&mut lw, *d, decl, w, &sym);
            lw.out.funcs.push(f);
            sym
        });
        let body_sym = format!("__law_body_{idx}");
        let body_fn = lower_law_body(&mut lw, *d, decl, &body_sym);
        lw.out.funcs.push(body_fn);

        let mut param_dec_syms = Vec::with_capacity(param_ids.len());
        let mut param_ir_tys = Vec::with_capacity(param_ids.len());
        for &tid in param_ids {
            let sym = dec_ctx.ensure_type(&mut lw, tid);
            let ir_ty = dec_ctx.ir_ty(&mut lw, tid);
            param_dec_syms.push(sym);
            param_ir_tys.push(ir_ty);
        }

        let export_sym = format!("__law_{idx}");
        let wrapper = build_law_wrapper(
            &export_sym,
            when_sym.as_deref(),
            &body_sym,
            &param_dec_syms,
            &param_ir_tys,
        );
        lw.out.funcs.push(wrapper);
    }

    lw.drain_jobs();
    if !lw.diags.is_empty() {
        return Err(Diagnostics(std::mem::take(&mut lw.diags)));
    }

    // Build an empty `main` calling only `init.globals`, so the test module requires no host capabilities.
    let mut main_fb = Fb::new("main");
    main_fb.emit0(Op::Call {
        callee: "init.globals".into(),
        args: vec![],
    });
    main_fb.term(ir::Terminator::Ret(vec![]));
    lw.out.funcs.push(main_fb.finish());

    let mut module = std::mem::take(&mut lw.out);
    if !module.imports.is_empty() {
        return Err(Diagnostics(vec![Diagnostic::new(
            "OXS-E0125",
            "laws test module unexpectedly imported host functions".to_string(),
            None,
        )]));
    }

    let _opt_stats = ir::opt::optimize(&mut module, opts.opt_level);
    let vopts = ir::VerifyOptions {
        allow_user_bridge: opts.custom_runtime.is_some(),
        ..ir::VerifyOptions::default()
    };
    // the Ownership verifier is mandatory on the compiler's own output (stage 8.IR2 S6, spec 11): the extended checks
    // (O-1 on every use, O-2, O-4/O-4b, V-ATTR-3) are errors too, except in the split-generated poll and cancel bodies
    // (spec 5.3). The code generator re-verifies at `Core` only, so the model runs once.
    let errs = ir::host::verify_with_interfaces(&module, ir::VerifyOptions { level: ir::VerifyLevel::OwnershipStrict, ..vopts }, interfaces);
    if !errs.is_empty() {
        return Err(Diagnostics(
            errs.iter()
                .take(20)
                .map(|e| Diagnostic::new("OXS-E0702", e.to_string(), None))
                .collect(),
        ));
    }

    let copts = oxiscript_wasm::CompileOptions {
        limits: None,
        interfaces: interfaces.to_vec(),
        needs: Some(Vec::new()),
        verify: vopts,
        runtime: opts.runtime,
        validate_output: opts.validate_output,
        target: opts.target,
        debug_runtime: opts.debug_runtime,
        opt: opts.opt_level,
        rust_crates: oxiscript_check::rust_crates_allowed(src, &opts.rust),
        instrument_fuel: opts.instrument_fuel,
        custom_runtime: opts.custom_runtime.clone(),
        ..oxiscript_wasm::CompileOptions::default()
    };
    let wasm = oxiscript_wasm::compile(&module, &copts).map_err(|d| convert_wasm(&d))?;
    Ok(LawsCompiled {
        wasm,
        laws: laws_meta,
        types,
    })
}

// ---------------------------------------------------------------------------
// Type extraction (handles recursive types cleanly)
// ---------------------------------------------------------------------------

struct TypeExtractor<'c> {
    ck: &'c mut Checked,
    table: LawTypeTable,
    cache: HashMap<Ty, LawTypeId>,
    /// Types `check_supported` already accepted: a type DAG (`S2 { a: S1; b: S1 }` ...) is walked once per type,
    /// not once per path (BAD ACTOR release 0.0.6, REL-02: 2^n before). Cleared when a check fails, because an
    /// entry may have assumed a type still on the stack to be supported.
    checked: HashSet<Ty>,
}

impl<'c> TypeExtractor<'c> {
    fn check_supported(&mut self, ty: Ty, visiting: &mut HashSet<Ty>) -> Result<(), String> {
        if self.cache.contains_key(&ty) || self.checked.contains(&ty) || !visiting.insert(ty) {
            return Ok(());
        }
        let kind = self.ck.tys.kind(ty).clone();
        let res = match kind {
            TyKind::Bool | TyKind::Num(_) | TyKind::Str => Ok(()),
            TyKind::Array(inner) | TyKind::Nullable(inner) => self.check_supported(inner, visiting),
            TyKind::Adt(def, args) => match self.ck.defs[def.0 as usize].kind {
                DefKind::Enum => Ok(()),
                DefKind::Struct => {
                    let map = tparam_map(self.ck, def, &args);
                    let fields = self.ck.records.get(&def).map(|r| r.fields.clone()).unwrap_or_default();
                    for f in fields.iter().filter(|f| !f.is_static) {
                        let ft = self.ck.tys.subst(f.ty, &map);
                        if matches!(self.ck.tys.kind(ft), TyKind::Void) {
                            continue;
                        }
                        self.check_supported(ft, visiting)?;
                    }
                    Ok(())
                }
                DefKind::Union => {
                    let umap = tparam_map(self.ck, def, &args);
                    let variants = self.ck.unions.get(&def).map(|s| s.variants.clone()).unwrap_or_default();
                    for v in variants {
                        let vtps = self.ck.defs[v.def.0 as usize].tparams.clone();
                        let vargs: Vec<Ty> = v.args.iter().map(|a| self.ck.tys.subst(*a, &umap)).collect();
                        let vmap: Vec<(oxiscript_check::ParamId, Ty)> = vtps.into_iter().zip(vargs).collect();
                        let fields = self.ck.records.get(&v.def).map(|r| r.fields.clone()).unwrap_or_default();
                        for f in fields.iter().filter(|f| !f.is_static) {
                            let ft = self.ck.tys.subst(f.ty, &vmap);
                            if matches!(self.ck.tys.kind(ft), TyKind::Void) {
                                continue;
                            }
                            self.check_supported(ft, visiting)?;
                        }
                    }
                    Ok(())
                }
                _ => Err(format!("parameter type `{}` is not supported by `oxi test`", show_ty(self.ck, ty))),
            },
            _ => Err(format!("parameter type `{}` is not supported by `oxi test`", show_ty(self.ck, ty))),
        };
        visiting.remove(&ty);
        if res.is_ok() {
            self.checked.insert(ty);
        }
        res
    }

    fn extract(&mut self, ty: Ty) -> Result<LawTypeId, String> {
        let mut visiting = HashSet::new();
        if let Err(e) = self.check_supported(ty, &mut visiting) {
            self.checked.clear();
            return Err(e);
        }
        Ok(self.extract_unchecked(ty))
    }

    fn extract_unchecked(&mut self, ty: Ty) -> LawTypeId {
        if let Some(&id) = self.cache.get(&ty) {
            return id;
        }
        // Reserve a slot before recursing so recursive unions/arrays resolve to the same id.
        let id = LawTypeId(self.table.defs.len());
        self.table.defs.push(LawTypeNode::Bool);
        self.cache.insert(ty, id);

        let node = match self.ck.tys.kind(ty).clone() {
            TyKind::Bool => LawTypeNode::Bool,
            TyKind::Num(n) => match n {
                NumTy::I8 => LawTypeNode::I8,
                NumTy::I16 => LawTypeNode::I16,
                NumTy::I32 => LawTypeNode::I32,
                NumTy::I64 => LawTypeNode::I64,
                NumTy::U8 => LawTypeNode::U8,
                NumTy::U16 => LawTypeNode::U16,
                NumTy::U32 => LawTypeNode::U32,
                NumTy::U64 => LawTypeNode::U64,
                NumTy::F32 => LawTypeNode::F32,
                NumTy::F64 => LawTypeNode::F64,
            },
            TyKind::Str => LawTypeNode::Str,
            TyKind::Nullable(inner) => {
                let inner_id = self.extract_unchecked(inner);
                LawTypeNode::Nullable(inner_id)
            }
            TyKind::Array(elem) => {
                let elem_id = self.extract_unchecked(elem);
                LawTypeNode::Array(elem_id)
            }
            TyKind::Adt(def, args) => match self.ck.defs[def.0 as usize].kind {
                DefKind::Enum => {
                    let sig = self.ck.enums.get(&def).cloned();
                    LawTypeNode::Enum {
                        name: self.ck.defs[def.0 as usize].name.clone(),
                        repr: sig.as_ref().map_or(NumTy::I32, |e| e.repr),
                        members: sig.map_or_else(Vec::new, |e| e.members),
                    }
                }
                DefKind::Struct => {
                    let map = tparam_map(self.ck, def, &args);
                    let mut fields = Vec::new();
                    if let Some(rec) = self.ck.records.get(&def).cloned() {
                        for f in rec.fields.iter().filter(|f| !f.is_static) {
                            let ft = self.ck.tys.subst(f.ty, &map);
                            if matches!(self.ck.tys.kind(ft), TyKind::Void) {
                                continue;
                            }
                            let fid = self.extract_unchecked(ft);
                            fields.push((f.name.clone(), fid));
                        }
                    }
                    LawTypeNode::Struct {
                        name: self.ck.defs[def.0 as usize].name.clone(),
                        def_id: def,
                        targs: args.to_vec(),
                        fields,
                    }
                }
                DefKind::Union => {
                    let umap = tparam_map(self.ck, def, &args);
                    let sig = self.ck.unions.get(&def).cloned();
                    let discr_field = sig.as_ref().map_or_else(|| "kind".to_string(), |s| s.discr_field.clone());
                    let mut variants = Vec::new();
                    if let Some(sig) = sig {
                        for v in sig.variants {
                            let vtps = self.ck.defs[v.def.0 as usize].tparams.clone();
                            let vargs: Vec<Ty> = v.args.iter().map(|a| self.ck.tys.subst(*a, &umap)).collect();
                            let vmap: Vec<(oxiscript_check::ParamId, Ty)> = vtps.into_iter().zip(vargs).collect();
                            let mut fields = Vec::new();
                            if let Some(rec) = self.ck.records.get(&v.def).cloned() {
                                for f in rec.fields.iter().filter(|f| !f.is_static) {
                                    let ft = self.ck.tys.subst(f.ty, &vmap);
                                    if matches!(self.ck.tys.kind(ft), TyKind::Void) {
                                        continue;
                                    }
                                    let fid = self.extract_unchecked(ft);
                                    fields.push((f.name.clone(), fid));
                                }
                            }
                            variants.push(LawVariant {
                                discr: v.value,
                                fields,
                            });
                        }
                    }
                    LawTypeNode::Union {
                        name: self.ck.defs[def.0 as usize].name.clone(),
                        def_id: def,
                        targs: args.to_vec(),
                        discr_field,
                        variants,
                    }
                }
                _ => unreachable!("checked by check_supported"),
            },
            _ => unreachable!("checked by check_supported"),
        };
        self.table.defs[id.0] = node;
        id
    }
}

/// A type as text for law reports, at most about 1 KiB: an alias DAG (`type T2 = Pair<T1, T1>` ...) would otherwise
/// print 2^n characters (BAD ACTOR release 0.0.6, REL-02).
fn show_ty(ck: &Checked, ty: Ty) -> String {
    let mut out = String::new();
    show_ty_into(ck, ty, &mut out);
    out
}

fn show_ty_into(ck: &Checked, ty: Ty, out: &mut String) {
    const MAX_SHOW_BYTES: usize = 1024;
    if out.len() > MAX_SHOW_BYTES {
        if !out.ends_with("...") {
            out.push_str("...");
        }
        return;
    }
    match ck.tys.kind(ty) {
        TyKind::Error => out.push_str("<error>"),
        TyKind::Never => out.push_str("never"),
        TyKind::Void => out.push_str("void"),
        TyKind::Bool => out.push_str("bool"),
        TyKind::Str => out.push_str("string"),
        TyKind::Null => out.push_str("null"),
        TyKind::Num(n) => out.push_str(&format!("{n:?}").to_ascii_lowercase()),
        TyKind::Array(t) => {
            show_ty_into(ck, *t, out);
            out.push_str("[]");
        }
        TyKind::Nullable(t) => {
            show_ty_into(ck, *t, out);
            out.push_str(" | null");
        }
        TyKind::Adt(d, args) => {
            out.push_str(&ck.defs[d.0 as usize].name);
            if !args.is_empty() {
                out.push('<');
                for (k, a) in args.iter().enumerate() {
                    if k > 0 {
                        out.push_str(", ");
                    }
                    show_ty_into(ck, *a, out);
                }
                out.push('>');
            }
        }
        TyKind::Variants(d, _, _) => out.push_str(&ck.defs[d.0 as usize].name),
        TyKind::Param(p) => out.push_str(&ck.params[p.0 as usize].name),
        TyKind::Fn(ps, r) => {
            out.push('(');
            for (k, p) in ps.iter().enumerate() {
                if k > 0 {
                    out.push_str(", ");
                }
                show_ty_into(ck, *p, out);
            }
            out.push_str(") => ");
            show_ty_into(ck, *r, out);
        }
    }
}

fn tparam_map(ck: &Checked, def: DefId, args: &[Ty]) -> Vec<(oxiscript_check::ParamId, Ty)> {
    ck.defs[def.0 as usize]
        .tparams
        .iter()
        .copied()
        .zip(args.iter().copied())
        .collect()
}

// ---------------------------------------------------------------------------
// Lowering a law `when` precondition and body into `-> bool` functions
// ---------------------------------------------------------------------------

fn bind_law_params<'c, 'a>(fx: &mut Fx<'_, 'c, 'a>, m: usize, decl: &'a LawDecl) {
    for p in &decl.params {
        let Some(&l) = fx.lw.ck.modules[m].binding_local.get(&p.name.id) else {
            continue;
        };
        let pty = fx.lw.ck.modules[m].locals[l.0 as usize].ty;
        if let Some(irt) = fx.lw.repr(pty) {
            let v = fx.fb.param("p", irt, false);
            fx.bind_param(l, v);
        }
    }
    fx.fb.f.rets.push(It::Bool);
}

fn lower_law_when<'c, 'a>(
    lw: &mut Lw<'c, 'a>,
    def: DefId,
    decl: &'a LawDecl,
    when_expr: &'a oxiscript_syntax::Expr,
    sym: &str,
) -> ir::Func {
    let info = lw.ck.defs[def.0 as usize].clone();
    let m = info.module as usize;
    let mut fx = Fx::new(lw, sym, m, Vec::new());
    fx.fn_def = Some(def);
    fx.ret_ty = oxiscript_check::ty::BOOL;
    fx.scan_assigned_body(|sc| sc.visit_expr(when_expr));
    bind_law_params(&mut fx, m, decl);

    let cond = fx.expr(when_expr);
    if !fx.dead {
        let cv = cond.val();
        fx.emit_return(Some(cv));
    }
    fx.finish()
}

fn lower_law_body<'c, 'a>(lw: &mut Lw<'c, 'a>, def: DefId, decl: &'a LawDecl, sym: &str) -> ir::Func {
    let info = lw.ck.defs[def.0 as usize].clone();
    let m = info.module as usize;
    let mut fx = Fx::new(lw, sym, m, Vec::new());
    fx.fn_def = Some(def);
    fx.ret_ty = oxiscript_check::ty::BOOL;
    fx.scan_assigned_body(|sc| sc.visit_block(&decl.body));
    bind_law_params(&mut fx, m, decl);

    fx.push_scope();
    for s in &decl.body.stmts {
        fx.stmt(s);
    }
    if !fx.dead {
        if let Some(tail) = &decl.body.tail {
            let res: Opnd = fx.expr(tail);
            if !fx.dead {
                let rv = res.val();
                fx.pop_scope();
                fx.emit_return(Some(rv));
            } else {
                fx.pop_scope();
            }
        } else {
            fx.pop_scope();
            let t = fx.fb.emit1(Op::Const(Const::Bool(true)), It::Bool);
            fx.emit_return(Some(t));
        }
    } else {
        fx.pop_scope();
    }
    fx.finish()
}

fn release_managed_args(fb: &mut Fb, args: &[oxiscript_ir::ValueId], tys: &[It]) {
    for (v, ty) in args.iter().zip(tys.iter()) {
        if ty.is_managed() {
            fb.emit0(Op::Release { val: *v });
        }
    }
}

fn build_law_wrapper(
    export_sym: &str,
    when_sym: Option<&str>,
    body_sym: &str,
    param_dec_syms: &[String],
    param_ir_tys: &[It],
) -> ir::Func {
    let mut fb = Fb::new(export_sym);
    fb.f.export = true;
    fb.attr("export_name", &[export_sym]);
    let buf = fb.param("buf", It::Array(Box::new(It::U8)), false);
    fb.f.rets.push(It::I32);

    let zero = fb.emit1(Op::Const(Const::Int(0)), It::I32);
    fb.emit0(Op::GlobalSet {
        name: "__law_cursor".into(),
        val: zero,
    });

    let mut args = Vec::with_capacity(param_dec_syms.len());
    for (dec, ty) in param_dec_syms.iter().zip(param_ir_tys.iter()) {
        let v = fb.emit1(
            Op::Call {
                callee: dec.clone(),
                args: vec![buf],
            },
            ty.clone(),
        );
        args.push(v);
    }

    if let Some(ws) = when_sym {
        let cond = fb.emit1(
            Op::Call {
                callee: ws.to_string(),
                args: args.clone(),
            },
            It::Bool,
        );
        let pass_blk = fb.new_block("when_ok");
        let skip_blk = fb.new_block("when_skip");
        fb.term(Terminator::BrIf {
            cond,
            then: tgt(pass_blk, &[]),
            els: tgt(skip_blk, &[]),
        });
        fb.cur = skip_blk;
        release_managed_args(&mut fb, &args, param_ir_tys);
        let discard = fb.emit1(Op::Const(Const::Int(0)), It::I32);
        fb.term(Terminator::Ret(vec![discard]));
        fb.cur = pass_blk;
    }

    let ok = fb.emit1(
        Op::Call {
            callee: body_sym.to_string(),
            args: args.clone(),
        },
        It::Bool,
    );
    release_managed_args(&mut fb, &args, param_ir_tys);

    let one = fb.emit1(Op::Const(Const::Int(1)), It::I32);
    let two = fb.emit1(Op::Const(Const::Int(2)), It::I32);
    let code = fb.emit1(
        Op::Select {
            cond: ok,
            a: one,
            b: two,
        },
        It::I32,
    );
    fb.term(Terminator::Ret(vec![code]));
    fb.finish()
}

// ---------------------------------------------------------------------------
// OxiIR binary decoders
// ---------------------------------------------------------------------------

struct DecoderGen<'t> {
    table: &'t LawTypeTable,
    syms: HashMap<LawTypeId, String>,
}

impl<'t> DecoderGen<'t> {
    fn new(table: &'t LawTypeTable) -> Self {
        Self {
            table,
            syms: HashMap::new(),
        }
    }

    fn ir_ty(&self, lw: &mut Lw<'_, '_>, id: LawTypeId) -> It {
        match &self.table.defs[id.0] {
            LawTypeNode::Bool => It::Bool,
            LawTypeNode::I8 => It::I8,
            LawTypeNode::I16 => It::I16,
            LawTypeNode::I32 => It::I32,
            LawTypeNode::I64 => It::I64,
            LawTypeNode::U8 => It::U8,
            LawTypeNode::U16 => It::U16,
            LawTypeNode::U32 => It::U32,
            LawTypeNode::U64 => It::U64,
            LawTypeNode::F32 => It::F32,
            LawTypeNode::F64 => It::F64,
            LawTypeNode::Str => It::Str,
            LawTypeNode::Enum { repr, .. } => crate::types::num_ir(*repr),
            LawTypeNode::Nullable(inner) => {
                let it = self.ir_ty(lw, *inner);
                lw.nullable_of(it)
            }
            LawTypeNode::Array(elem) => {
                let et = self.ir_ty(lw, *elem);
                It::Array(Box::new(et))
            }
            LawTypeNode::Struct { def_id, targs, .. } => It::Ref(lw.struct_name(*def_id, targs)),
            LawTypeNode::Union { def_id, targs, .. } => It::Ref(lw.union_name(*def_id, targs)),
        }
    }

    fn emit_primitives(&self, lw: &mut Lw<'_, '_>) {
        lw.out.funcs.push(build_dec_u8());
        lw.out.funcs.push(build_dec_uint("__law.dec_u16", It::U16, 2));
        lw.out.funcs.push(build_dec_uint("__law.dec_u32", It::U32, 4));
        lw.out.funcs.push(build_dec_uint("__law.dec_u64", It::U64, 8));
        lw.out.funcs.push(build_dec_str());
    }

    fn ensure_type(&mut self, lw: &mut Lw<'_, '_>, id: LawTypeId) -> String {
        if let Some(s) = self.syms.get(&id) {
            return s.clone();
        }
        let prim = match &self.table.defs[id.0] {
            LawTypeNode::U8 => Some("__law.dec_u8"),
            LawTypeNode::U16 => Some("__law.dec_u16"),
            LawTypeNode::U32 => Some("__law.dec_u32"),
            LawTypeNode::U64 => Some("__law.dec_u64"),
            LawTypeNode::Str => Some("__law.dec_str"),
            LawTypeNode::Enum { repr: NumTy::U8, .. } => Some("__law.dec_u8"),
            LawTypeNode::Enum { repr: NumTy::U16, .. } => Some("__law.dec_u16"),
            LawTypeNode::Enum { repr: NumTy::U32, .. } => Some("__law.dec_u32"),
            LawTypeNode::Enum { repr: NumTy::U64, .. } => Some("__law.dec_u64"),
            _ => None,
        };
        if let Some(p) = prim {
            let s = p.to_string();
            self.syms.insert(id, s.clone());
            return s;
        }
        let sym = format!("__law.dec_t{}", id.0);
        // Pre-insert symbol before recursing so recursive unions/arrays resolve cleanly.
        self.syms.insert(id, sym.clone());

        let func = match self.table.defs[id.0].clone() {
            LawTypeNode::Bool => build_dec_bool(&sym),
            LawTypeNode::U8 => return "__law.dec_u8".into(),
            LawTypeNode::U16 => return "__law.dec_u16".into(),
            LawTypeNode::U32 => return "__law.dec_u32".into(),
            LawTypeNode::U64 => return "__law.dec_u64".into(),
            LawTypeNode::I8 => build_dec_conv(&sym, "__law.dec_u8", It::U8, It::I8),
            LawTypeNode::I16 => build_dec_conv(&sym, "__law.dec_u16", It::U16, It::I16),
            LawTypeNode::I32 => build_dec_conv(&sym, "__law.dec_u32", It::U32, It::I32),
            LawTypeNode::I64 => build_dec_conv(&sym, "__law.dec_u64", It::U64, It::I64),
            LawTypeNode::F32 => build_dec_float(&sym, "__law.dec_u32", It::U32, It::F32),
            LawTypeNode::F64 => build_dec_float(&sym, "__law.dec_u64", It::U64, It::F64),
            LawTypeNode::Str => return "__law.dec_str".into(),
            LawTypeNode::Enum { repr, .. } => {
                let target = crate::types::num_ir(repr);
                match repr {
                    NumTy::U8 => return "__law.dec_u8".into(),
                    NumTy::U16 => return "__law.dec_u16".into(),
                    NumTy::U32 => return "__law.dec_u32".into(),
                    NumTy::U64 => return "__law.dec_u64".into(),
                    NumTy::I8 => build_dec_conv(&sym, "__law.dec_u8", It::U8, target),
                    NumTy::I16 => build_dec_conv(&sym, "__law.dec_u16", It::U16, target),
                    NumTy::I32 => build_dec_conv(&sym, "__law.dec_u32", It::U32, target),
                    NumTy::I64 => build_dec_conv(&sym, "__law.dec_u64", It::U64, target),
                    NumTy::F32 | NumTy::F64 => unreachable!(),
                }
            }
            LawTypeNode::Nullable(inner) => {
                let inner_dec = self.ensure_type(lw, inner);
                let inner_ir = self.ir_ty(lw, inner);
                let opt_ir = lw.nullable_of(inner_ir.clone());
                let box_name = if inner_ir.is_managed() {
                    None
                } else {
                    Some(lw.box_type(&inner_ir))
                };
                build_dec_nullable(&sym, &inner_dec, &inner_ir, &opt_ir, box_name.as_deref())
            }
            LawTypeNode::Array(elem) => {
                let elem_dec = self.ensure_type(lw, elem);
                let elem_ir = self.ir_ty(lw, elem);
                build_dec_array(&sym, &elem_dec, &elem_ir)
            }
            LawTypeNode::Struct { def_id, targs, fields, .. } => {
                let ir_ty = lw.struct_name(def_id, &targs);
                let mut fdecs = Vec::with_capacity(fields.len());
                for (fname, fid) in fields {
                    let fdec = self.ensure_type(lw, fid);
                    let fir = self.ir_ty(lw, fid);
                    fdecs.push((fname, fdec, fir));
                }
                build_dec_struct(&sym, &ir_ty, &fdecs)
            }
            LawTypeNode::Union { def_id, targs, variants, .. } => {
                let ir_ty = lw.union_name(def_id, &targs);
                let mut vdecs = Vec::with_capacity(variants.len());
                for (vi, v) in variants.into_iter().enumerate() {
                    let vname = lw.variant_name(&ir_ty, vi as u32);
                    let mut fdecs = Vec::with_capacity(v.fields.len());
                    for (fname, fid) in v.fields {
                        let fdec = self.ensure_type(lw, fid);
                        let fir = self.ir_ty(lw, fid);
                        fdecs.push((fname, fdec, fir));
                    }
                    vdecs.push((vname, fdecs));
                }
                build_dec_union(&sym, &ir_ty, &vdecs)
            }
        };
        lw.out.funcs.push(func);
        sym
    }
}

fn build_dec_u8() -> ir::Func {
    let mut fb = Fb::new("__law.dec_u8");
    let buf = fb.param("buf", It::Array(Box::new(It::U8)), false);
    fb.f.rets.push(It::U8);
    let pos = fb.emit1(Op::GlobalGet { name: "__law_cursor".into() }, It::I32);
    let b = fb.emit1(Op::ArrayGet { arr: buf, idx: pos }, It::U8);
    let one = fb.emit1(Op::Const(Const::Int(1)), It::I32);
    let next = fb.emit1(
        Op::Bin {
            op: BinOp::Add,
            ovf: Ovf::Trap,
            a: pos,
            b: one,
        },
        It::I32,
    );
    fb.emit0(Op::GlobalSet {
        name: "__law_cursor".into(),
        val: next,
    });
    fb.term(Terminator::Ret(vec![b]));
    fb.finish()
}

fn build_dec_uint(name: &str, ty: It, byte_count: usize) -> ir::Func {
    let mut fb = Fb::new(name);
    let buf = fb.param("buf", It::Array(Box::new(It::U8)), false);
    fb.f.rets.push(ty.clone());
    let mut acc = fb.emit1(Op::Const(Const::Int(0)), ty.clone());
    for i in 0..byte_count {
        let b = fb.emit1(
            Op::Call {
                callee: "__law.dec_u8".into(),
                args: vec![buf],
            },
            It::U8,
        );
        let wide = fb.emit1(Op::Conv { ovf: Ovf::Wrap, a: b }, ty.clone());
        let shifted = if i == 0 {
            wide
        } else {
            let sh = fb.emit1(Op::Const(Const::Int((i * 8) as i128)), ty.clone());
            fb.emit1(
                Op::Bin {
                    op: BinOp::Shl,
                    ovf: Ovf::Wrap,
                    a: wide,
                    b: sh,
                },
                ty.clone(),
            )
        };
        if i == 0 {
            acc = shifted;
        } else {
            acc = fb.emit1(
                Op::Bin {
                    op: BinOp::Or,
                    ovf: Ovf::Trap,
                    a: acc,
                    b: shifted,
                },
                ty.clone(),
            );
        }
    }
    fb.term(Terminator::Ret(vec![acc]));
    fb.finish()
}

fn build_dec_bool(name: &str) -> ir::Func {
    let mut fb = Fb::new(name);
    let buf = fb.param("buf", It::Array(Box::new(It::U8)), false);
    fb.f.rets.push(It::Bool);
    let b = fb.emit1(
        Op::Call {
            callee: "__law.dec_u8".into(),
            args: vec![buf],
        },
        It::U8,
    );
    let zero = fb.emit1(Op::Const(Const::Int(0)), It::U8);
    let res = fb.emit1(
        Op::Cmp {
            op: CmpOp::Ne,
            a: b,
            b: zero,
        },
        It::Bool,
    );
    fb.term(Terminator::Ret(vec![res]));
    fb.finish()
}

fn build_dec_conv(name: &str, inner_dec: &str, from: It, to: It) -> ir::Func {
    let mut fb = Fb::new(name);
    let buf = fb.param("buf", It::Array(Box::new(It::U8)), false);
    fb.f.rets.push(to.clone());
    let raw = fb.emit1(
        Op::Call {
            callee: inner_dec.to_string(),
            args: vec![buf],
        },
        from,
    );
    let res = fb.emit1(Op::Conv { ovf: Ovf::Wrap, a: raw }, to);
    fb.term(Terminator::Ret(vec![res]));
    fb.finish()
}

fn build_dec_float(name: &str, inner_dec: &str, from: It, to: It) -> ir::Func {
    let mut fb = Fb::new(name);
    let buf = fb.param("buf", It::Array(Box::new(It::U8)), false);
    fb.f.rets.push(to.clone());
    let raw = fb.emit1(
        Op::Call {
            callee: inner_dec.to_string(),
            args: vec![buf],
        },
        from,
    );
    let res = fb.emit1(Op::Bitcast { a: raw }, to);
    fb.term(Terminator::Ret(vec![res]));
    fb.finish()
}

fn build_dec_str() -> ir::Func {
    let mut fb = Fb::new("__law.dec_str");
    let buf = fb.param("buf", It::Array(Box::new(It::U8)), false);
    fb.f.rets.push(It::Str);

    let len_u = fb.emit1(
        Op::Call {
            callee: "__law.dec_u32".into(),
            args: vec![buf],
        },
        It::U32,
    );
    let len = fb.emit1(Op::Conv { ovf: Ovf::Wrap, a: len_u }, It::I32);
    let tmp = fb.emit1(Op::ArrayNew { len }, It::Array(Box::new(It::U8)));
    let zero = fb.emit1(Op::Const(Const::Int(0)), It::I32);
    let one = fb.emit1(Op::Const(Const::Int(1)), It::I32);

    let loop_blk = fb.new_block("loop");
    let body_blk = fb.new_block("body");
    let done_blk = fb.new_block("done");
    let idx = fb.block_param(loop_blk, "i", It::I32);

    fb.term(Terminator::Br(tgt(loop_blk, &[zero])));
    fb.cur = loop_blk;
    let done = fb.emit1(
        Op::Cmp {
            op: CmpOp::Ge,
            a: idx,
            b: len,
        },
        It::Bool,
    );
    fb.term(Terminator::BrIf {
        cond: done,
        then: tgt(done_blk, &[]),
        els: tgt(body_blk, &[]),
    });

    fb.cur = body_blk;
    let byte = fb.emit1(
        Op::Call {
            callee: "__law.dec_u8".into(),
            args: vec![buf],
        },
        It::U8,
    );
    fb.emit0(Op::ArraySet {
        arr: tmp,
        idx,
        val: byte,
    });
    let next = fb.emit1(
        Op::Bin {
            op: BinOp::Add,
            ovf: Ovf::Trap,
            a: idx,
            b: one,
        },
        It::I32,
    );
    fb.term(Terminator::Br(tgt(loop_blk, &[next])));

    fb.cur = done_blk;
    let s = fb.emit1(Op::StrFromUtf8 { bytes: tmp, len }, It::Str);
    fb.emit0(Op::Release { val: tmp });
    fb.term(Terminator::Ret(vec![s]));
    fb.finish()
}

fn build_dec_nullable(
    name: &str,
    inner_dec: &str,
    inner_ir: &It,
    opt_ir: &It,
    box_name: Option<&str>,
) -> ir::Func {
    let mut fb = Fb::new(name);
    let buf = fb.param("buf", It::Array(Box::new(It::U8)), false);
    fb.f.rets.push(opt_ir.clone());

    let tag = fb.emit1(
        Op::Call {
            callee: "__law.dec_u8".into(),
            args: vec![buf],
        },
        It::U8,
    );
    let zero = fb.emit1(Op::Const(Const::Int(0)), It::U8);
    let is_null = fb.emit1(
        Op::Cmp {
            op: CmpOp::Eq,
            a: tag,
            b: zero,
        },
        It::Bool,
    );
    let null_blk = fb.new_block("null");
    let some_blk = fb.new_block("some");
    fb.term(Terminator::BrIf {
        cond: is_null,
        then: tgt(null_blk, &[]),
        els: tgt(some_blk, &[]),
    });

    fb.cur = null_blk;
    let nval = fb.emit1(Op::Null, opt_ir.clone());
    fb.term(Terminator::Ret(vec![nval]));

    fb.cur = some_blk;
    let v = fb.emit1(
        Op::Call {
            callee: inner_dec.to_string(),
            args: vec![buf],
        },
        inner_ir.clone(),
    );
    let wrapped = match box_name {
        None => {
            if matches!(inner_ir, It::Opt(_)) {
                v
            } else {
                fb.emit1(Op::Opt { val: v }, opt_ir.clone())
            }
        }
        Some(nb) => {
            let obj = fb.emit1(
                Op::Alloc(TypeRef {
                    ty: nb.to_string(),
                    variant: None,
                }),
                It::Ref(nb.to_string()),
            );
            fb.emit0(Op::SetField {
                field: FieldRef {
                    ty: nb.to_string(),
                    variant: None,
                    field: "v".into(),
                },
                obj,
                val: v,
                init: true,
            });
            fb.emit1(Op::Opt { val: obj }, opt_ir.clone())
        }
    };
    fb.term(Terminator::Ret(vec![wrapped]));
    fb.finish()
}

fn build_dec_array(name: &str, elem_dec: &str, elem_ir: &It) -> ir::Func {
    let arr_ty = It::Array(Box::new(elem_ir.clone()));
    let mut fb = Fb::new(name);
    let buf = fb.param("buf", It::Array(Box::new(It::U8)), false);
    fb.f.rets.push(arr_ty.clone());

    let len_u = fb.emit1(
        Op::Call {
            callee: "__law.dec_u32".into(),
            args: vec![buf],
        },
        It::U32,
    );
    let len = fb.emit1(Op::Conv { ovf: Ovf::Wrap, a: len_u }, It::I32);
    let arr = fb.emit1(Op::ArrayEmpty, arr_ty);
    let zero = fb.emit1(Op::Const(Const::Int(0)), It::I32);
    let one = fb.emit1(Op::Const(Const::Int(1)), It::I32);

    let loop_blk = fb.new_block("loop");
    let body_blk = fb.new_block("body");
    let done_blk = fb.new_block("done");
    let idx = fb.block_param(loop_blk, "i", It::I32);

    fb.term(Terminator::Br(tgt(loop_blk, &[zero])));
    fb.cur = loop_blk;
    let done = fb.emit1(
        Op::Cmp {
            op: CmpOp::Ge,
            a: idx,
            b: len,
        },
        It::Bool,
    );
    fb.term(Terminator::BrIf {
        cond: done,
        then: tgt(done_blk, &[]),
        els: tgt(body_blk, &[]),
    });

    fb.cur = body_blk;
    let elem = fb.emit1(
        Op::Call {
            callee: elem_dec.to_string(),
            args: vec![buf],
        },
        elem_ir.clone(),
    );
    fb.emit0(Op::ArrayPush { arr, val: elem });
    let next = fb.emit1(
        Op::Bin {
            op: BinOp::Add,
            ovf: Ovf::Trap,
            a: idx,
            b: one,
        },
        It::I32,
    );
    fb.term(Terminator::Br(tgt(loop_blk, &[next])));

    fb.cur = done_blk;
    fb.term(Terminator::Ret(vec![arr]));
    fb.finish()
}

fn build_dec_struct(name: &str, ir_ty: &str, fields: &[(String, String, It)]) -> ir::Func {
    let mut fb = Fb::new(name);
    let buf = fb.param("buf", It::Array(Box::new(It::U8)), false);
    fb.f.rets.push(It::Ref(ir_ty.to_string()));

    let obj = fb.emit1(
        Op::Alloc(TypeRef {
            ty: ir_ty.to_string(),
            variant: None,
        }),
        It::Ref(ir_ty.to_string()),
    );
    for (fname, fdec, fty) in fields {
        let val = fb.emit1(
            Op::Call {
                callee: fdec.clone(),
                args: vec![buf],
            },
            fty.clone(),
        );
        fb.emit0(Op::SetField {
            field: FieldRef {
                ty: ir_ty.to_string(),
                variant: None,
                field: fname.clone(),
            },
            obj,
            val,
            init: true,
        });
    }
    fb.term(Terminator::Ret(vec![obj]));
    fb.finish()
}

fn build_dec_union(
    name: &str,
    ir_ty: &str,
    variants: &[(String, Vec<(String, String, It)>)],
) -> ir::Func {
    let mut fb = Fb::new(name);
    let buf = fb.param("buf", It::Array(Box::new(It::U8)), false);
    fb.f.rets.push(It::Ref(ir_ty.to_string()));

    let tag = fb.emit1(
        Op::Call {
            callee: "__law.dec_u32".into(),
            args: vec![buf],
        },
        It::U32,
    );
    let done_blk = fb.new_block("done");
    let res_val = fb.block_param(done_blk, "res", It::Ref(ir_ty.to_string()));
    let trap_blk = fb.new_block("bad_tag");

    let mut cases = Vec::with_capacity(variants.len());
    let mut case_blks = Vec::with_capacity(variants.len());
    for i in 0..variants.len() {
        let b = fb.new_block(&format!("v{i}"));
        cases.push((i as i64, tgt(b, &[])));
        case_blks.push(b);
    }

    fb.term(Terminator::Switch {
        value: tag,
        cases,
        default: tgt(trap_blk, &[]),
    });

    fb.cur = trap_blk;
    fb.term(Terminator::Trap(TrapKind::Bounds));

    for (blk, (vname, fields)) in case_blks.into_iter().zip(variants.iter()) {
        fb.cur = blk;
        let obj = fb.emit1(
            Op::Alloc(TypeRef {
                ty: ir_ty.to_string(),
                variant: Some(vname.clone()),
            }),
            It::Ref(ir_ty.to_string()),
        );
        for (fname, fdec, fty) in fields {
            let val = fb.emit1(
                Op::Call {
                    callee: fdec.clone(),
                    args: vec![buf],
                },
                fty.clone(),
            );
            fb.emit0(Op::SetField {
                field: FieldRef {
                    ty: ir_ty.to_string(),
                    variant: Some(vname.clone()),
                    field: fname.clone(),
                },
                obj,
                val,
                init: true,
            });
        }
        fb.term(Terminator::Br(tgt(done_blk, &[obj])));
    }

    fb.cur = done_blk;
    fb.term(Terminator::Ret(vec![res_val]));
    fb.finish()
}
