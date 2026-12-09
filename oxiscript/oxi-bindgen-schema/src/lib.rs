//! Shared Rust AST -> OxiScript schema analysis and `.oxs` code generation for `oxi-bindgen`.
//!
//! Used both by `oxi-bindgen-macros` (at proc-macro expansion time) and by `oxi-bindgen::schema`
//! (for tooling and local `rust:./crates/<name>` crates).

#![allow(
    clippy::similar_names,
    clippy::format_push_string,
    clippy::too_many_lines,
    clippy::doc_markdown,
    clippy::match_same_arms,
    clippy::single_match_else,
    clippy::useless_format,
    clippy::redundant_else,
    clippy::explicit_iter_loop,
    clippy::needless_pass_by_value,
    clippy::unnecessary_wraps
)]

use std::collections::{BTreeMap, BTreeSet};
use syn::spanned::Spanned;
use syn::{
    Attribute, Expr, Fields, FnArg, GenericArgument, Ident, ImplItem, Item, ItemEnum, ItemMod,
    ItemStruct, Lit, Meta, Pat, PathArguments, ReturnType, Signature, Token, Type, Visibility,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrimTy {
    Bool,
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    I64,
    U64,
    F32,
    F64,
}

impl PrimTy {
    pub fn from_ident(s: &str) -> Option<Self> {
        Some(match s {
            "bool" => Self::Bool,
            "i8" => Self::I8,
            "u8" => Self::U8,
            "i16" => Self::I16,
            "u16" => Self::U16,
            "i32" => Self::I32,
            "u32" => Self::U32,
            "i64" => Self::I64,
            "u64" => Self::U64,
            "f32" => Self::F32,
            "f64" => Self::F64,
            _ => return None,
        })
    }

    pub fn oxs_name(&self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::I8 => "i8",
            Self::U8 => "u8",
            Self::I16 => "i16",
            Self::U16 => "u16",
            Self::I32 => "i32",
            Self::U32 => "u32",
            Self::I64 => "i64",
            Self::U64 => "u64",
            Self::F32 => "f32",
            Self::F64 => "f64",
        }
    }

    pub fn rust_ty(&self) -> &'static str {
        self.oxs_name()
    }

    pub fn ffi_rust_ty(&self) -> &'static str {
        match self {
            Self::I64 => "i64",
            Self::U64 => "u64",
            Self::F32 => "f32",
            Self::F64 => "f64",
            _ => "i32",
        }
    }

    pub fn rt_ty_variant(&self) -> &'static str {
        match self {
            Self::Bool => "Bool",
            Self::I8 => "I8",
            Self::U8 => "U8",
            Self::I16 => "I16",
            Self::U16 => "U16",
            Self::I32 => "I32",
            Self::U32 => "U32",
            Self::I64 => "I64",
            Self::U64 => "U64",
            Self::F32 => "F32",
            Self::F64 => "F64",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OxiTy {
    Unit,
    Prim(PrimTy),
    Str { borrowed: bool, oxi_borrowed: bool },
    Bytes { borrowed: bool, oxi_borrowed: bool },
    Vec { elem: Box<OxiTy>, borrowed: bool, oxi_borrowed: bool },
    Option(Box<OxiTy>),
    Result(Box<OxiTy>),
    Struct(String),
    Enum(String),
    Handle(String),
    Callback { params: Vec<OxiTy>, ret: Box<OxiTy> },
}

impl OxiTy {
    pub fn oxs_type(&self) -> String {
        match self {
            Self::Unit => "void".into(),
            Self::Prim(p) => p.oxs_name().into(),
            Self::Str { .. } => "string".into(),
            Self::Bytes { .. } => "u8[]".into(),
            Self::Vec { elem, .. } => format!("{}[]", elem.oxs_type()),
            Self::Option(inner) => format!("{} | null", inner.oxs_type()),
            Self::Result(inner) => {
                let inner_oxs = if matches!(&**inner, Self::Unit) {
                    "bool".to_string()
                } else {
                    inner.oxs_type()
                };
                format!("Result<{inner_oxs}, string>")
            }
            Self::Struct(n) | Self::Enum(n) | Self::Handle(n) => n.clone(),
            Self::Callback { params, ret } => {
                let ps: Vec<String> = params
                    .iter()
                    .enumerate()
                    .map(|(i, p)| format!("a{i}: {}", p.oxs_type()))
                    .collect();
                format!("({}) => {}", ps.join(", "), ret.oxs_type())
            }
        }
    }

    pub fn is_direct_prim_vec(&self) -> Option<&PrimTy> {
        match self {
            Self::Vec { elem, .. } => match &**elem {
                OxiTy::Prim(p) => Some(p),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn is_plain_scalar_return(&self) -> bool {
        matches!(self, Self::Unit | Self::Prim(_))
    }
}

#[derive(Clone, Debug)]
pub struct StructField {
    pub rust_name: String,
    pub oxs_name: String,
    pub ty: OxiTy,
}

#[derive(Clone, Debug)]
pub struct StructDef {
    pub name: String,
    pub implements_eq: bool,
    pub fields: Vec<StructField>,
}

impl StructDef {
    /// Whether this struct has only primitive fields (<= 6 fields) and can be passed directly
    /// as flattened scalar Wasm args without allocating a temporary `u8[]`.
    pub fn is_flat_scalar_pass(&self) -> bool {
        self.fields.len() <= 6 && self.fields.iter().all(|f| matches!(f.ty, OxiTy::Prim(_)))
    }
}

#[derive(Clone, Debug)]
pub struct EnumDef {
    pub name: String,
    pub variants: Vec<(String, Option<i64>)>,
}

#[derive(Clone, Debug)]
pub struct FnParam {
    pub rust_name: String,
    pub oxs_name: String,
    pub ty: OxiTy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OxiTokenKind {
    None,
    Shared,
    Mut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelfKind {
    None,
    Ref,
    Mut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GenericKind {
    None,
    SortBy,
    BinarySearchBy,
    FilterBy,
}

#[derive(Clone, Debug)]
pub struct FnDef {
    pub rust_name: String,
    pub oxs_name: String,
    pub oxb_name: String,
    pub doc: Option<String>,
    pub oxi_token: OxiTokenKind,
    pub self_kind: SelfKind,
    pub is_ctor: bool,
    pub params: Vec<FnParam>,
    pub ret: OxiTy,
    pub concrete_types: Vec<PrimTy>,
    pub index_generic: Option<(String, GenericKind)>,
    pub err_as_nullable: bool,
}

#[derive(Clone, Debug)]
pub struct ClassDef {
    pub name: String,
    pub methods: Vec<FnDef>,
}

#[derive(Clone, Debug)]
pub struct ExportParamIr {
    pub ty: IrTySpec,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IrTySpec {
    Void,
    Prim(PrimTy),
    Str,
    Bytes,
    Array(Box<IrTySpec>),
    Fn(Vec<IrTySpec>, Vec<IrTySpec>),
}

#[derive(Clone, Debug)]
pub struct ExportSpecModel {
    pub krate: String,
    pub field: String,
    pub params: Vec<IrTySpec>,
    pub ret: IrTySpec,
}

#[derive(Clone, Debug)]
pub struct ModuleSchema {
    pub name: String,
    pub aliases: Vec<String>,
    pub enums: Vec<EnumDef>,
    pub structs: Vec<StructDef>,
    pub classes: Vec<ClassDef>,
    pub functions: Vec<FnDef>,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug)]
pub struct ExportAttr {
    pub is_class: bool,
    pub eq: bool,
    pub is_ctor: bool,
    pub name_override: Option<String>,
    pub krate_override: Option<String>,
    pub concrete_types: Vec<PrimTy>,
    pub index_generic: Option<(String, GenericKind)>,
    pub err_as_nullable: bool,
}

#[derive(Clone, Debug)]
pub struct ModuleAttr {
    pub name: String,
    pub aliases: Vec<String>,
}

pub fn to_camel_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut cap = false;
    for ch in s.chars() {
        if ch == '_' {
            if !out.is_empty() {
                cap = true;
            }
        } else if cap {
            out.push(ch.to_ascii_uppercase());
            cap = false;
        } else {
            out.push(ch);
        }
    }
    out
}

pub fn to_snake_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for (i, ch) in s.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if i > 0 && !out.ends_with('_') {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

pub fn is_oxi_attr(attr: &Attribute, which: &str) -> bool {
    let segs: Vec<String> = attr.path().segments.iter().map(|s| s.ident.to_string()).collect();
    match segs.as_slice() {
        [a, b] => (a == "oxi" || a == "oxi_bindgen") && b == which,
        [a] => a == which,
        _ => false,
    }
}

pub fn parse_module_attr(tokens: proc_macro2::TokenStream) -> syn::Result<ModuleAttr> {
    let mut name: Option<String> = None;
    let mut aliases: Vec<String> = Vec::new();
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("name") {
            let lit: Lit = meta.value()?.parse()?;
            if let Lit::Str(s) = lit {
                name = Some(s.value());
                return Ok(());
            }
            return Err(meta.error("expected string literal for `name`"));
        }
        if meta.path.is_ident("alias") {
            let lit: Lit = meta.value()?.parse()?;
            if let Lit::Str(s) = lit {
                aliases.push(s.value());
                return Ok(());
            }
            return Err(meta.error("expected string literal for `alias`"));
        }
        if meta.path.is_ident("aliases") {
            let content;
            syn::parenthesized!(content in meta.input);
            while !content.is_empty() {
                let lit: Lit = content.parse()?;
                if let Lit::Str(s) = lit {
                    aliases.push(s.value());
                } else {
                    return Err(content.error("expected string literal"));
                }
                if content.peek(Token![,]) {
                    let _: Token![,] = content.parse()?;
                }
            }
            return Ok(());
        }
        Err(meta.error("unknown #[oxi::module] argument (expected `name`, `alias`, `aliases`)"))
    });
    syn::parse::Parser::parse2(parser, tokens)?;
    let name = name.ok_or_else(|| syn::Error::new(proc_macro2::Span::call_site(), "#[oxi::module] requires `name = \"...\"`"))?;
    Ok(ModuleAttr { name, aliases })
}

pub fn parse_export_attr(tokens: proc_macro2::TokenStream) -> syn::Result<ExportAttr> {
    let mut out = ExportAttr {
        is_class: false,
        eq: false,
        is_ctor: false,
        name_override: None,
        krate_override: None,
        concrete_types: Vec::new(),
        index_generic: None,
        err_as_nullable: false,
    };
    if tokens.is_empty() {
        return Ok(out);
    }
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("class") {
            out.is_class = true;
            return Ok(());
        }
        if meta.path.is_ident("eq") {
            out.eq = true;
            return Ok(());
        }
        if meta.path.is_ident("constructor") {
            out.is_ctor = true;
            return Ok(());
        }
        if meta.path.is_ident("name") {
            let lit: Lit = meta.value()?.parse()?;
            if let Lit::Str(s) = lit {
                out.name_override = Some(s.value());
                return Ok(());
            }
            return Err(meta.error("expected string literal"));
        }
        if meta.path.is_ident("crate") {
            let lit: Lit = meta.value()?.parse()?;
            if let Lit::Str(s) = lit {
                out.krate_override = Some(s.value());
                return Ok(());
            }
            return Err(meta.error("expected string literal"));
        }
        if meta.path.is_ident("types") {
            let content;
            syn::parenthesized!(content in meta.input);
            while !content.is_empty() {
                let id: Ident = content.parse()?;
                let p = PrimTy::from_ident(&id.to_string())
                    .ok_or_else(|| syn::Error::new(id.span(), "expected primitive numeric/bool type"))?;
                out.concrete_types.push(p);
                if content.peek(Token![,]) {
                    let _: Token![,] = content.parse()?;
                }
            }
            return Ok(());
        }
        if meta.path.is_ident("index_generic") {
            let content;
            syn::parenthesized!(content in meta.input);
            let tparam: Ident = content.parse()?;
            let mut kind = GenericKind::SortBy;
            if content.peek(Token![,]) {
                let _: Token![,] = content.parse()?;
                let k_id: Ident = content.parse()?;
                if k_id != "kind" {
                    return Err(syn::Error::new(k_id.span(), "expected `kind = \"...\"`"));
                }
                let _: Token![=] = content.parse()?;
                let lit: Lit = content.parse()?;
                let Lit::Str(s) = lit else {
                    return Err(syn::Error::new(lit.span(), "expected string literal"));
                };
                kind = match s.value().as_str() {
                    "sort_by" => GenericKind::SortBy,
                    "binary_search_by" => GenericKind::BinarySearchBy,
                    "filter_by" => GenericKind::FilterBy,
                    other => return Err(syn::Error::new(s.span(), format!("unknown index_generic kind `{other}`"))),
                };
            }
            out.index_generic = Some((tparam.to_string(), kind));
            return Ok(());
        }
        if meta.path.is_ident("err_as_nullable") {
            out.err_as_nullable = true;
            return Ok(());
        }
        Err(meta.error("unknown #[oxi::export] option"))
    });
    syn::parse::Parser::parse2(parser, tokens)?;
    Ok(out)
}

fn export_attr_from_attrs(attrs: &[Attribute]) -> syn::Result<Option<ExportAttr>> {
    let mut found: Option<ExportAttr> = None;
    let mut is_ctor = false;
    for a in attrs {
        if is_oxi_attr(a, "constructor") {
            is_ctor = true;
            continue;
        }
        if is_oxi_attr(a, "export") {
            let parsed = match &a.meta {
                Meta::Path(_) => ExportAttr {
                    is_class: false,
                    eq: false,
                    is_ctor: false,
                    name_override: None,
                    krate_override: None,
                    concrete_types: Vec::new(),
                    index_generic: None,
                    err_as_nullable: false,
                },
                Meta::List(ml) => parse_export_attr(ml.tokens.clone())?,
                Meta::NameValue(_) => {
                    return Err(syn::Error::new(a.span(), "expected `#[oxi::export]` or `#[oxi::export(...)]`"));
                }
            };
            found = Some(parsed);
        }
    }
    if let Some(ref mut f) = found {
        if is_ctor {
            f.is_ctor = true;
        }
    } else if is_ctor {
        found = Some(ExportAttr {
            is_class: false,
            eq: false,
            is_ctor: true,
            name_override: None,
            krate_override: None,
            concrete_types: Vec::new(),
            index_generic: None,
            err_as_nullable: false,
        });
    }
    Ok(found)
}

fn extract_doc(attrs: &[Attribute]) -> Option<String> {
    let mut lines = Vec::new();
    for a in attrs {
        if a.path().is_ident("doc") {
            if let Meta::NameValue(nv) = &a.meta {
                if let Expr::Lit(el) = &nv.value {
                    if let Lit::Str(s) = &el.lit {
                        lines.push(s.value().trim().to_string());
                    }
                }
            }
        }
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join(" "))
    }
}

#[derive(Clone, Copy)]
pub struct TypeEnv<'a> {
    pub self_class: Option<&'a str>,
    pub structs: &'a BTreeSet<String>,
    pub enums: &'a BTreeSet<String>,
    pub classes: &'a BTreeSet<String>,
    pub generic_tparam: Option<&'a str>,
}

fn strip_parens(mut ty: &Type) -> &Type {
    while let Type::Paren(p) = ty {
        ty = &p.elem;
    }
    ty
}

fn last_segment(ty: &Type) -> Option<&syn::PathSegment> {
    if let Type::Path(tp) = strip_parens(ty) {
        tp.path.segments.last()
    } else {
        None
    }
}

fn is_oxi_token_ref(ty: &Type) -> Option<OxiTokenKind> {
    let Type::Reference(tr) = strip_parens(ty) else { return None };
    let seg = last_segment(&tr.elem)?;
    if seg.ident == "Oxi" {
        Some(if tr.mutability.is_some() { OxiTokenKind::Mut } else { OxiTokenKind::Shared })
    } else {
        None
    }
}

pub fn parse_oxi_type(ty: &Type, env: TypeEnv<'_>) -> syn::Result<OxiTy> {
    let ty = strip_parens(ty);
    match ty {
        Type::Tuple(t) if t.elems.is_empty() => Ok(OxiTy::Unit),
        Type::Reference(tr) => {
            if tr.mutability.is_some() {
                return Err(syn::Error::new(ty.span(), "mutable references are not supported across the OxiScript boundary"));
            }
            match strip_parens(&tr.elem) {
                Type::Path(tp) if tp.path.is_ident("str") => Ok(OxiTy::Str { borrowed: true, oxi_borrowed: false }),
                Type::Slice(ts) => {
                    let elem = parse_oxi_type(&ts.elem, env)?;
                    if matches!(elem, OxiTy::Prim(PrimTy::U8)) {
                        Ok(OxiTy::Bytes { borrowed: true, oxi_borrowed: false })
                    } else {
                        Ok(OxiTy::Vec { elem: Box::new(elem), borrowed: true, oxi_borrowed: false })
                    }
                }
                _ => Err(syn::Error::new(ty.span(), "unsupported reference type for oxi-bindgen (use `&str`, `&[u8]`, `&[T]`, or `&Oxi<'_>`)")),
            }
        }
        Type::Path(tp) => {
            let seg = tp.path.segments.last().ok_or_else(|| syn::Error::new(ty.span(), "empty type path"))?;
            let id = seg.ident.to_string();
            if id == "Self" {
                let cls = env.self_class.ok_or_else(|| syn::Error::new(ty.span(), "`Self` outside class impl"))?;
                return Ok(OxiTy::Handle(cls.to_string()));
            }
            if let Some(gt) = env.generic_tparam {
                if id == gt {
                    return Ok(OxiTy::Struct(gt.to_string()));
                }
            }
            if id == "usize" || id == "isize" {
                return Err(syn::Error::new(ty.span(), "use fixed-width `u32`/`i32` or `u64`/`i64` instead of `usize`/`isize`"));
            }
            if let Some(p) = PrimTy::from_ident(&id) {
                return Ok(OxiTy::Prim(p));
            }
            if id == "String" {
                return Ok(OxiTy::Str { borrowed: false, oxi_borrowed: false });
            }
            if id == "OxiStr" {
                return Ok(OxiTy::Str { borrowed: true, oxi_borrowed: true });
            }
            if id == "OxiBytes" {
                return Ok(OxiTy::Bytes { borrowed: true, oxi_borrowed: true });
            }
            if id == "OxiSlice" {
                let PathArguments::AngleBracketed(ab) = &seg.arguments else {
                    return Err(syn::Error::new(ty.span(), "OxiSlice requires `<'_, T>`"));
                };
                let inner_ty = ab.args.iter().find_map(|a| match a {
                    GenericArgument::Type(t) => Some(t),
                    _ => None,
                }).ok_or_else(|| syn::Error::new(ty.span(), "OxiSlice missing element type"))?;
                let elem = parse_oxi_type(inner_ty, env)?;
                return Ok(OxiTy::Vec { elem: Box::new(elem), borrowed: true, oxi_borrowed: true });
            }
            if id == "Vec" {
                let PathArguments::AngleBracketed(ab) = &seg.arguments else {
                    return Err(syn::Error::new(ty.span(), "Vec requires `<T>`"));
                };
                let inner_ty = ab.args.iter().find_map(|a| match a {
                    GenericArgument::Type(t) => Some(t),
                    _ => None,
                }).ok_or_else(|| syn::Error::new(ty.span(), "Vec missing element type"))?;
                let elem = parse_oxi_type(inner_ty, env)?;
                if matches!(elem, OxiTy::Prim(PrimTy::U8)) {
                    return Ok(OxiTy::Bytes { borrowed: false, oxi_borrowed: false });
                }
                return Ok(OxiTy::Vec { elem: Box::new(elem), borrowed: false, oxi_borrowed: false });
            }
            if id == "Option" {
                let PathArguments::AngleBracketed(ab) = &seg.arguments else {
                    return Err(syn::Error::new(ty.span(), "Option requires `<T>`"));
                };
                let inner_ty = ab.args.iter().find_map(|a| match a {
                    GenericArgument::Type(t) => Some(t),
                    _ => None,
                }).ok_or_else(|| syn::Error::new(ty.span(), "Option missing inner type"))?;
                return Ok(OxiTy::Option(Box::new(parse_oxi_type(inner_ty, env)?)));
            }
            if id == "Result" {
                let PathArguments::AngleBracketed(ab) = &seg.arguments else {
                    return Err(syn::Error::new(ty.span(), "Result requires `<T, E>`"));
                };
                let mut tys = ab.args.iter().filter_map(|a| match a {
                    GenericArgument::Type(t) => Some(t),
                    _ => None,
                });
                let ok_ty = tys.next().ok_or_else(|| syn::Error::new(ty.span(), "Result missing Ok type"))?;
                return Ok(OxiTy::Result(Box::new(parse_oxi_type(ok_ty, env)?)));
            }
            if id == "OxiFn" {
                let PathArguments::AngleBracketed(ab) = &seg.arguments else {
                    return Err(syn::Error::new(ty.span(), "OxiFn requires `<(Args...), Ret>`"));
                };
                let mut tys = ab.args.iter().filter_map(|a| match a {
                    GenericArgument::Type(t) => Some(t),
                    _ => None,
                });
                let args_ty = tys.next().ok_or_else(|| syn::Error::new(ty.span(), "OxiFn missing args tuple"))?;
                let ret_ty = tys.next().ok_or_else(|| syn::Error::new(ty.span(), "OxiFn missing return type"))?;
                let params = match strip_parens(args_ty) {
                    Type::Tuple(tup) => tup
                        .elems
                        .iter()
                        .map(|t| parse_oxi_type(t, env))
                        .collect::<syn::Result<Vec<_>>>()?,
                    other => vec![parse_oxi_type(other, env)?],
                };
                let ret = parse_oxi_type(ret_ty, env)?;
                return Ok(OxiTy::Callback { params, ret: Box::new(ret) });
            }
            if env.classes.contains(&id) {
                return Ok(OxiTy::Handle(id));
            }
            if env.structs.contains(&id) {
                return Ok(OxiTy::Struct(id));
            }
            if env.enums.contains(&id) {
                return Ok(OxiTy::Enum(id));
            }
            Err(syn::Error::new(ty.span(), format!("unsupported type `{id}` for oxi-bindgen (export structs/classes/enums with `#[oxi::export]`)")))
        }
        _ => Err(syn::Error::new(ty.span(), "unsupported type form for oxi-bindgen")),
    }
}

pub fn analyze_fn(
    sig: &Signature,
    attrs: &[Attribute],
    attr: &ExportAttr,
    prefix: &str,
    self_class: Option<&str>,
    env: TypeEnv<'_>,
) -> syn::Result<FnDef> {
    let rust_name = sig.ident.to_string();
    let oxs_name = attr.name_override.clone().unwrap_or_else(|| to_camel_case(&rust_name));
    let oxb_name = match self_class {
        Some(c) => format!("oxb_{prefix}_{}_{}", to_snake_case(c), rust_name),
        None => format!("oxb_{prefix}_{rust_name}"),
    };
    let mut oxi_token = OxiTokenKind::None;
    let mut self_kind = SelfKind::None;
    let mut params = Vec::new();
    let generic_tparam = if attr.concrete_types.is_empty() {
        None
    } else {
        sig.generics.type_params().next().map(|tp| tp.ident.to_string())
    };
    let mut fn_env = env;
    fn_env.generic_tparam = generic_tparam.as_deref();

    for input in &sig.inputs {
        match input {
            FnArg::Receiver(r) => {
                if r.reference.is_none() {
                    return Err(syn::Error::new(r.span(), "methods must take `&self` or `&mut self`"));
                }
                self_kind = if r.mutability.is_some() { SelfKind::Mut } else { SelfKind::Ref };
            }
            FnArg::Typed(pt) => {
                if let Some(tk) = is_oxi_token_ref(&pt.ty) {
                    oxi_token = tk;
                    continue;
                }
                let p_rust = match &*pt.pat {
                    Pat::Ident(pi) => pi.ident.to_string(),
                    _ => format!("arg{}", params.len()),
                };
                let p_oxs = to_camel_case(&p_rust);
                let p_ty = parse_oxi_type(&pt.ty, fn_env)?;
                params.push(FnParam { rust_name: p_rust, oxs_name: p_oxs, ty: p_ty });
            }
        }
    }

    let ret = match &sig.output {
        ReturnType::Default => OxiTy::Unit,
        ReturnType::Type(_, t) => parse_oxi_type(t, fn_env)?,
    };

    Ok(FnDef {
        rust_name,
        oxs_name,
        oxb_name,
        doc: extract_doc(attrs),
        oxi_token,
        self_kind,
        is_ctor: attr.is_ctor,
        params,
        ret,
        concrete_types: attr.concrete_types.clone(),
        index_generic: attr.index_generic.clone(),
        err_as_nullable: attr.err_as_nullable,
    })
}

pub fn analyze_module(m: &ItemMod, mattr: &ModuleAttr) -> syn::Result<ModuleSchema> {
    let Some((_, items)) = &m.content else {
        return Err(syn::Error::new(m.span(), "#[oxi::module] requires an inline `mod name { ... }`"));
    };
    analyze_items(items, &mattr.name, &mattr.aliases)
}

pub fn analyze_items(items: &[Item], mod_name: &str, aliases: &[String]) -> syn::Result<ModuleSchema> {
    let mut struct_names = BTreeSet::new();
    let mut class_names = BTreeSet::new();
    let mut enum_names = BTreeSet::new();

    // First pass: discover exported type names.
    for item in items {
        match item {
            Item::Struct(s) => {
                if let Some(a) = export_attr_from_attrs(&s.attrs)? {
                    if a.is_class {
                        class_names.insert(s.ident.to_string());
                    } else {
                        struct_names.insert(s.ident.to_string());
                    }
                }
            }
            Item::Enum(e) if export_attr_from_attrs(&e.attrs)?.is_some() => {
                enum_names.insert(e.ident.to_string());
            }
            _ => {}
        }
    }

    let env = TypeEnv {
        self_class: None,
        structs: &struct_names,
        enums: &enum_names,
        classes: &class_names,
        generic_tparam: None,
    };

    let prefix = to_snake_case(mod_name);
    let mut structs = Vec::new();
    let mut enums = Vec::new();
    let mut class_map: BTreeMap<String, ClassDef> = BTreeMap::new();
    for c in &class_names {
        class_map.insert(c.clone(), ClassDef { name: c.clone(), methods: Vec::new() });
    }
    let mut functions = Vec::new();

    for item in items {
        match item {
            Item::Struct(s) => {
                if let Some(a) = export_attr_from_attrs(&s.attrs)? {
                    if !a.is_class {
                        structs.push(analyze_struct(s, &a, env)?);
                    }
                }
            }
            Item::Enum(e) => {
                if export_attr_from_attrs(&e.attrs)?.is_some() {
                    enums.push(analyze_enum(e)?);
                }
            }
            Item::Fn(f) => {
                if let Some(a) = export_attr_from_attrs(&f.attrs)? {
                    functions.push(analyze_fn(&f.sig, &f.attrs, &a, &prefix, None, env)?);
                }
            }
            Item::Impl(imp) if export_attr_from_attrs(&imp.attrs)?.is_some() => {
                let cls = match strip_parens(&imp.self_ty) {
                    Type::Path(tp) => tp.path.segments.last().map(|s| s.ident.to_string()),
                    _ => None,
                }
                .ok_or_else(|| syn::Error::new(imp.self_ty.span(), "expected class type name"))?;
                if !class_names.contains(&cls) {
                    return Err(syn::Error::new(imp.self_ty.span(), format!("`{cls}` must be marked `#[oxi::export(class)]`")));
                }
                let c_env = TypeEnv { self_class: Some(&cls), ..env };
                let entry = class_map.get_mut(&cls).expect("class registered");
                for ii in &imp.items {
                    if let ImplItem::Fn(mfn) = ii {
                        if !matches!(mfn.vis, Visibility::Public(_)) {
                            continue;
                        }
                        let ma = export_attr_from_attrs(&mfn.attrs)?.unwrap_or(ExportAttr {
                            is_class: false,
                            eq: false,
                            is_ctor: false,
                            name_override: None,
                            krate_override: None,
                            concrete_types: Vec::new(),
                            index_generic: None,
                            err_as_nullable: false,
                        });
                        entry.methods.push(analyze_fn(&mfn.sig, &mfn.attrs, &ma, &prefix, Some(&cls), c_env)?);
                    }
                }
            }
            _ => {}
        }
    }

    Ok(ModuleSchema {
        name: mod_name.to_string(),
        aliases: aliases.to_vec(),
        enums,
        structs,
        classes: class_map.into_values().collect(),
        functions,
    })
}

pub fn analyze_struct(s: &ItemStruct, attr: &ExportAttr, env: TypeEnv<'_>) -> syn::Result<StructDef> {
    let Fields::Named(nf) = &s.fields else {
        return Err(syn::Error::new(s.span(), "exported structs must have named fields"));
    };
    let mut fields = Vec::new();
    for f in &nf.named {
        let Some(id) = &f.ident else { continue };
        let rust_name = id.to_string();
        let oxs_name = to_camel_case(&rust_name);
        let ty = parse_oxi_type(&f.ty, env)?;
        fields.push(StructField { rust_name, oxs_name, ty });
    }
    Ok(StructDef {
        name: s.ident.to_string(),
        implements_eq: attr.eq,
        fields,
    })
}

pub fn analyze_enum(e: &ItemEnum) -> syn::Result<EnumDef> {
    let mut variants = Vec::new();
    for v in &e.variants {
        if !matches!(v.fields, Fields::Unit) {
            return Err(syn::Error::new(v.span(), "exported enums must have unit variants only"));
        }
        let disc = if let Some((_, Expr::Lit(el))) = &v.discriminant {
            if let Lit::Int(li) = &el.lit {
                Some(li.base10_parse::<i64>()?)
            } else {
                None
            }
        } else {
            None
        };
        variants.push((v.ident.to_string(), disc));
    }
    Ok(EnumDef { name: e.ident.to_string(), variants })
}

pub fn generate_module_from_src(mod_name: &str, src: &str) -> Result<(String, Vec<ExportSpecModel>), String> {
    let file = syn::parse_file(src).map_err(|e| format!("parse error: {e}"))?;
    let schema = analyze_items(&file.items, mod_name, &[]).map_err(|e| format!("schema error: {e}"))?;
    Ok((schema.oxs_shim(mod_name), schema.export_specs(mod_name)))
}

// =========================================================================
// OxiScript (.oxs) shim and IR export-table generation
// =========================================================================

impl ModuleSchema {
    pub fn struct_map(&self) -> BTreeMap<&str, &StructDef> {
        self.structs.iter().map(|s| (s.name.as_str(), s)).collect()
    }

    pub fn export_specs(&self, krate_name: &str) -> Vec<ExportSpecModel> {
        let smap = self.struct_map();
        let mut out = Vec::new();
        for cls in &self.classes {
            let prefix = to_snake_case(&self.name);
            let cname = to_snake_case(&cls.name);
            for m in &cls.methods {
                out.extend(fn_export_specs(m, krate_name, &smap));
            }
            out.push(ExportSpecModel {
                krate: krate_name.to_string(),
                field: format!("oxb_{prefix}_{cname}_drop"),
                params: vec![IrTySpec::Prim(PrimTy::I32)],
                ret: IrTySpec::Prim(PrimTy::I32),
            });
            out.push(ExportSpecModel {
                krate: krate_name.to_string(),
                field: format!("oxb_{prefix}_{cname}_live"),
                params: vec![],
                ret: IrTySpec::Prim(PrimTy::I32),
            });
        }
        for f in &self.functions {
            out.extend(fn_export_specs(f, krate_name, &smap));
        }
        out
    }

    pub fn oxs_shim(&self, target_mod_name: &str) -> String {
        let smap = self.struct_map();
        let mut s = String::new();
        s.push_str(&format!("// @generated by oxi-bindgen for `rust:{target_mod_name}` — do not edit by hand.\n"));

        // Collect all functions to see which helpers/imports are needed.
        let all_fns: Vec<&FnDef> = self
            .classes
            .iter()
            .flat_map(|c| c.methods.iter())
            .chain(self.functions.iter())
            .collect();

        let mut needs_take = false;
        let mut needs_utf8 = false;
        let mut needs_none = false;
        let mut needs_bits32 = false;
        let mut needs_bits64 = false;
        let mut needs_read = BTreeSet::new();
        let mut needs_write = BTreeSet::new();
        let mut needs_struct_dec = BTreeSet::new();
        let mut needs_struct_enc = BTreeSet::new();

        for f in &all_fns {
            scan_fn_needs(
                f,
                &smap,
                &mut needs_take,
                &mut needs_utf8,
                &mut needs_none,
                &mut needs_bits32,
                &mut needs_bits64,
                &mut needs_read,
                &mut needs_write,
                &mut needs_struct_dec,
                &mut needs_struct_enc,
            );
        }

        // Structs encoded/decoded recursively might pull in primitives/utf8/bits.
        if !needs_struct_dec.is_empty() || !needs_read.is_empty() {
            let mut visited = BTreeSet::new();
            let work: Vec<String> = needs_struct_dec.iter().cloned().collect();
            for st_name in work {
                scan_struct_dec_needs(
                    &st_name,
                    &smap,
                    &mut visited,
                    &mut needs_read,
                    &mut needs_utf8,
                    &mut needs_bits32,
                    &mut needs_bits64,
                    &mut needs_struct_dec,
                );
            }
        }
        if !needs_struct_enc.is_empty() || !needs_write.is_empty() {
            let mut visited = BTreeSet::new();
            let work: Vec<String> = needs_struct_enc.iter().cloned().collect();
            for st_name in work {
                scan_struct_enc_needs(
                    &st_name,
                    &smap,
                    &mut visited,
                    &mut needs_write,
                    &mut needs_bits32,
                    &mut needs_bits64,
                    &mut needs_struct_enc,
                );
            }
        }

        if needs_utf8 {
            s.push_str("import { fromUtf8 } from \"std/string\";\n");
        }
        let mut math_imports = Vec::new();
        if needs_bits32 {
            math_imports.push("bitsOfF32");
            math_imports.push("fromBitsF32");
        }
        if needs_bits64 {
            math_imports.push("bitsOf");
            math_imports.push("fromBits");
        }
        if !math_imports.is_empty() {
            s.push_str(&format!("import {{ {} }} from \"std/math\";\n", math_imports.join(", ")));
        }
        s.push('\n');

        // Enums + safe conversion helpers
        for e in &self.enums {
            s.push_str(&format!("export enum {} {{\n", e.name));
            for (vname, disc) in &e.variants {
                match disc {
                    Some(n) => s.push_str(&format!("  {vname} = {n},\n")),
                    None => s.push_str(&format!("  {vname},\n")),
                }
            }
            s.push_str("}\n\n");
            if let Some((first_v, _)) = e.variants.first() {
                s.push_str(&format!("function _rdEnum_{}(v: i32): {} {{\n", e.name, e.name));
                let mut next_d = 0i64;
                for (vname, disc) in &e.variants {
                    let d = disc.unwrap_or(next_d);
                    next_d = d + 1;
                    s.push_str(&format!("  if (v === {d}) {{\n    return {}.{vname};\n  }}\n", e.name));
                }
                s.push_str(&format!("  return {}.{first_v};\n}}\n\n", e.name));

                s.push_str(&format!("function _wrEnum_{}(e: {}): i32 {{\n  switch (e) {{\n", e.name, e.name));
                let mut next_d = 0i64;
                for (vname, disc) in &e.variants {
                    let d = disc.unwrap_or(next_d);
                    next_d = d + 1;
                    s.push_str(&format!("    case {}.{vname}:\n      return {d};\n", e.name));
                }
                s.push_str("  }\n}\n\n");
            }
        }

        // Structs
        for st in &self.structs {
            let eq = if st.implements_eq { " implements Eq" } else { "" };
            s.push_str(&format!("export struct {}{eq} {{\n", st.name));
            for f in &st.fields {
                s.push_str(&format!("  {}: {};\n", f.oxs_name, f.ty.oxs_type()));
            }
            s.push_str("}\n\n");
        }

        // Handle token (private) if any classes exist
        if !self.classes.is_empty() {
            s.push_str("class _OxiHandleToken {}\n\n");
        }

        // Low-level @intrinsic declarations
        if needs_take {
            s.push_str("@intrinsic(\"rust:oxb_take\")\nfunction rawTake(out: u8[]): i32 {\n  return 0;\n}\n\n");
            s.push_str("@intrinsic(\"array_new_u8\")\nfunction newBytes(len: i32): u8[] {\n  return [];\n}\n\n");
            s.push_str("function takeBytes(n: i32): u8[] {\n  const buf = newBytes(n);\n  rawTake(buf);\n  return buf;\n}\n\n");
        }
        if needs_utf8 {
            s.push_str("function takeText(n: i32): string {\n  const r = fromUtf8(takeBytes(n));\n  switch (r.kind) {\n    case \"ok\":\n      return r.value;\n    case \"err\":\n      return \"invalid UTF-8 from a linked crate\";\n  }\n}\n\n");
            s.push_str("function errText(code: i32): string {\n  return takeText(-(code + 1));\n}\n\n");
        }
        if needs_none {
            s.push_str("function noneCode(): i32 {\n  return -2147483647 - 1;\n}\n\n");
        }

        // Binary cursor helpers (emitted only as needed)
        emit_wire_helpers(&mut s, &needs_read, &needs_write, &needs_struct_dec, &needs_struct_enc, &smap);

        // Emit @intrinsic functions for classes and free functions
        let prefix = to_snake_case(&self.name);
        for cls in &self.classes {
            let cname = to_snake_case(&cls.name);
            for m in &cls.methods {
                emit_raw_intrinsics(&mut s, m, &smap);
            }
            s.push_str(&format!(
                "@intrinsic(\"rust:oxb_{prefix}_{cname}_drop\")\nfunction raw_{cname}_drop(handle: i32): i32 {{\n  return 0;\n}}\n\n"
            ));
            s.push_str(&format!(
                "@intrinsic(\"rust:oxb_{prefix}_{cname}_live\")\nfunction raw_{cname}_live(): i32 {{\n  return 0;\n}}\n\n"
            ));
        }
        for f in &self.functions {
            emit_raw_intrinsics(&mut s, f, &smap);
        }

        // Emit classes
        for cls in &self.classes {
            let cname = to_snake_case(&cls.name);
            let has_ctor = cls.methods.iter().any(|m| m.is_ctor);
            s.push_str(&format!("export class {} {{\n", cls.name));
            s.push_str("  private _handle: i32;\n\n");
            if !has_ctor {
                s.push_str("  constructor(_tok: _OxiHandleToken, handle: i32) {\n    this._handle = handle;\n  }\n\n");
            }
            for m in &cls.methods {
                emit_oxs_method(&mut s, cls, m, &smap);
            }
            s.push_str(&format!(
                "  deinit(): void {{\n    if (this._handle !== 0) {{\n      raw_{cname}_drop(this._handle);\n      this._handle = 0;\n    }}\n  }}\n\n"
            ));
            s.push_str(&format!(
                "  static liveHandles(): i32 {{\n    return raw_{cname}_live();\n  }}\n"
            ));
            s.push_str("}\n\n");
        }

        // Emit exported free functions
        for f in &self.functions {
            emit_oxs_free_fn(&mut s, f, &smap);
        }

        s
    }
}

fn raw_fn_name(oxb_name: &str) -> String {
    format!("raw_{}", oxb_name.strip_prefix("oxb_").unwrap_or(oxb_name))
}

fn fn_export_specs(f: &FnDef, krate_name: &str, smap: &BTreeMap<&str, &StructDef>) -> Vec<ExportSpecModel> {
    if !f.concrete_types.is_empty() {
        return f
            .concrete_types
            .iter()
            .map(|p| {
                let mut params = Vec::new();
                for fp in &f.params {
                    let sub = subst_tparam(&fp.ty, f.index_generic.as_ref().map(|x| x.0.as_str()), p);
                    push_ir_param_types(&sub, smap, &mut params);
                }
                let r_sub = subst_tparam(&f.ret, None, p);
                let ret = ir_ret_type(&r_sub);
                ExportSpecModel {
                    krate: krate_name.to_string(),
                    field: format!("{}_{}", f.oxb_name, p.oxs_name()),
                    params,
                    ret,
                }
            })
            .collect();
    }
    let mut params = Vec::new();
    if f.self_kind != SelfKind::None {
        params.push(IrTySpec::Prim(PrimTy::I32));
    }
    for fp in &f.params {
        push_ir_param_types(&fp.ty, smap, &mut params);
    }
    let ret = ir_ret_type(&f.ret);
    vec![ExportSpecModel {
        krate: krate_name.to_string(),
        field: f.oxb_name.clone(),
        params,
        ret,
    }]
}

fn subst_tparam(ty: &OxiTy, tp: Option<&str>, p: &PrimTy) -> OxiTy {
    let target = tp.unwrap_or("T");
    match ty {
        OxiTy::Struct(n) if n == target || n == "T" => OxiTy::Prim(p.clone()),
        OxiTy::Vec { elem, borrowed, oxi_borrowed } => OxiTy::Vec {
            elem: Box::new(subst_tparam(elem, tp, p)),
            borrowed: *borrowed,
            oxi_borrowed: *oxi_borrowed,
        },
        OxiTy::Option(i) => OxiTy::Option(Box::new(subst_tparam(i, tp, p))),
        OxiTy::Result(i) => OxiTy::Result(Box::new(subst_tparam(i, tp, p))),
        other => other.clone(),
    }
}

fn push_ir_param_types(ty: &OxiTy, smap: &BTreeMap<&str, &StructDef>, out: &mut Vec<IrTySpec>) {
    match ty {
        OxiTy::Prim(p) => out.push(IrTySpec::Prim(p.clone())),
        OxiTy::Enum(_) | OxiTy::Handle(_) => out.push(IrTySpec::Prim(PrimTy::I32)),
        OxiTy::Str { .. } => out.push(IrTySpec::Str),
        OxiTy::Bytes { .. } => out.push(IrTySpec::Bytes),
        OxiTy::Vec { .. } => out.push(IrTySpec::Bytes),
        OxiTy::Struct(name) => {
            if let Some(st) = smap.get(name.as_str()) {
                if st.is_flat_scalar_pass() {
                    for f in &st.fields {
                        push_ir_param_types(&f.ty, smap, out);
                    }
                    return;
                }
            }
            out.push(IrTySpec::Bytes);
        }
        OxiTy::Option(_) => out.push(IrTySpec::Bytes),
        OxiTy::Callback { params, ret } => {
            let ps: Vec<IrTySpec> = params.iter().map(ir_cb_ty).collect();
            let rs = if **ret == OxiTy::Unit { vec![] } else { vec![ir_cb_ty(ret)] };
            out.push(IrTySpec::Fn(ps, rs));
        }
        OxiTy::Unit | OxiTy::Result(_) => {}
    }
}

fn ir_cb_ty(ty: &OxiTy) -> IrTySpec {
    match ty {
        OxiTy::Prim(p) => IrTySpec::Prim(p.clone()),
        OxiTy::Str { .. } => IrTySpec::Str,
        OxiTy::Bytes { .. } => IrTySpec::Bytes,
        OxiTy::Enum(_) | OxiTy::Handle(_) => IrTySpec::Prim(PrimTy::I32),
        _ => IrTySpec::Prim(PrimTy::I32),
    }
}

fn ir_ret_type(ty: &OxiTy) -> IrTySpec {
    match ty {
        OxiTy::Unit => IrTySpec::Void,
        OxiTy::Prim(p) => IrTySpec::Prim(p.clone()),
        OxiTy::Enum(_) => IrTySpec::Prim(PrimTy::I32),
        _ => IrTySpec::Prim(PrimTy::I32),
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_fn_needs(
    f: &FnDef,
    smap: &BTreeMap<&str, &StructDef>,
    needs_take: &mut bool,
    needs_utf8: &mut bool,
    needs_none: &mut bool,
    needs_bits32: &mut bool,
    needs_bits64: &mut bool,
    needs_read: &mut BTreeSet<&'static str>,
    needs_write: &mut BTreeSet<&'static str>,
    needs_struct_dec: &mut BTreeSet<String>,
    needs_struct_enc: &mut BTreeSet<String>,
) {
    // Check params
    for fp in &f.params {
        scan_param_needs(&fp.ty, smap, needs_bits32, needs_bits64, needs_write, needs_struct_enc);
    }
    // Check return
    scan_ret_needs(
        &f.ret,
        smap,
        needs_take,
        needs_utf8,
        needs_none,
        needs_bits32,
        needs_bits64,
        needs_read,
        needs_struct_dec,
    );
    if matches!(f.ret, OxiTy::Result(_)) {
        *needs_take = true;
        *needs_utf8 = true;
    }
}

fn scan_param_needs(
    ty: &OxiTy,
    smap: &BTreeMap<&str, &StructDef>,
    needs_bits32: &mut bool,
    needs_bits64: &mut bool,
    needs_write: &mut BTreeSet<&'static str>,
    needs_struct_enc: &mut BTreeSet<String>,
) {
    match ty {
        OxiTy::Vec { elem, .. } => {
            needs_write.insert("u32");
            scan_wire_write_ty(elem, needs_bits32, needs_bits64, needs_write, needs_struct_enc);
        }
        OxiTy::Struct(name) => {
            if let Some(st) = smap.get(name.as_str()) {
                if !st.is_flat_scalar_pass() {
                    needs_struct_enc.insert(name.clone());
                }
            }
        }
        OxiTy::Option(inner) => {
            needs_write.insert("u8");
            scan_wire_write_ty(inner, needs_bits32, needs_bits64, needs_write, needs_struct_enc);
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_ret_needs(
    ty: &OxiTy,
    smap: &BTreeMap<&str, &StructDef>,
    needs_take: &mut bool,
    needs_utf8: &mut bool,
    needs_none: &mut bool,
    needs_bits32: &mut bool,
    needs_bits64: &mut bool,
    needs_read: &mut BTreeSet<&'static str>,
    needs_struct_dec: &mut BTreeSet<String>,
) {
    match ty {
        OxiTy::Unit | OxiTy::Prim(_) | OxiTy::Enum(_) | OxiTy::Handle(_) => {}
        OxiTy::Str { .. } => {
            *needs_take = true;
            *needs_utf8 = true;
        }
        OxiTy::Bytes { .. } => {
            *needs_take = true;
        }
        OxiTy::Vec { elem, .. } => {
            *needs_take = true;
            needs_read.insert("u32");
            scan_wire_read_ty(elem, needs_utf8, needs_bits32, needs_bits64, needs_read, needs_struct_dec);
        }
        OxiTy::Struct(name) => {
            *needs_take = true;
            if smap.contains_key(name.as_str()) {
                needs_struct_dec.insert(name.clone());
            }
        }
        OxiTy::Option(inner) => {
            match &**inner {
                OxiTy::Handle(_) => {}
                OxiTy::Prim(p) => {
                    *needs_none = true;
                    *needs_take = true;
                    scan_wire_read_prim(p, needs_bits32, needs_bits64, needs_read);
                }
                OxiTy::Enum(_) => {
                    *needs_none = true;
                    *needs_take = true;
                    needs_read.insert("i32");
                }
                _ => {
                    *needs_none = true;
                    scan_ret_needs(inner, smap, needs_take, needs_utf8, needs_none, needs_bits32, needs_bits64, needs_read, needs_struct_dec);
                }
            }
        }
        OxiTy::Result(inner) => {
            *needs_take = true;
            *needs_utf8 = true;
            match &**inner {
                OxiTy::Unit | OxiTy::Prim(PrimTy::Bool) | OxiTy::Handle(_) => {}
                OxiTy::Enum(_) => {
                    needs_read.insert("i32");
                }
                OxiTy::Prim(p) => {
                    scan_wire_read_prim(p, needs_bits32, needs_bits64, needs_read);
                }
                _ => {
                    scan_ret_needs(inner, smap, needs_take, needs_utf8, needs_none, needs_bits32, needs_bits64, needs_read, needs_struct_dec);
                }
            }
        }
        OxiTy::Callback { .. } => {}
    }
}

fn scan_wire_read_prim(
    p: &PrimTy,
    needs_bits32: &mut bool,
    needs_bits64: &mut bool,
    needs_read: &mut BTreeSet<&'static str>,
) {
    match p {
        PrimTy::Bool => { needs_read.insert("bool"); }
        PrimTy::I8 => { needs_read.insert("i8"); }
        PrimTy::U8 => { needs_read.insert("u8"); }
        PrimTy::I16 => { needs_read.insert("i16"); }
        PrimTy::U16 => { needs_read.insert("u16"); }
        PrimTy::I32 => { needs_read.insert("i32"); }
        PrimTy::U32 => { needs_read.insert("u32"); }
        PrimTy::I64 => { needs_read.insert("i64"); }
        PrimTy::U64 => { needs_read.insert("u64"); }
        PrimTy::F32 => {
            *needs_bits32 = true;
            needs_read.insert("f32");
        }
        PrimTy::F64 => {
            *needs_bits64 = true;
            needs_read.insert("f64");
        }
    }
}

fn scan_wire_read_ty(
    ty: &OxiTy,
    needs_utf8: &mut bool,
    needs_bits32: &mut bool,
    needs_bits64: &mut bool,
    needs_read: &mut BTreeSet<&'static str>,
    needs_struct_dec: &mut BTreeSet<String>,
) {
    match ty {
        OxiTy::Prim(p) => scan_wire_read_prim(p, needs_bits32, needs_bits64, needs_read),
        OxiTy::Str { .. } => {
            *needs_utf8 = true;
            needs_read.insert("str");
        }
        OxiTy::Bytes { .. } => {
            needs_read.insert("bytes");
        }
        OxiTy::Vec { elem, .. } => {
            needs_read.insert("u32");
            scan_wire_read_ty(elem, needs_utf8, needs_bits32, needs_bits64, needs_read, needs_struct_dec);
        }
        OxiTy::Option(inner) => {
            needs_read.insert("u8");
            scan_wire_read_ty(inner, needs_utf8, needs_bits32, needs_bits64, needs_read, needs_struct_dec);
        }
        OxiTy::Struct(name) => {
            needs_struct_dec.insert(name.clone());
        }
        OxiTy::Enum(_) | OxiTy::Handle(_) => {
            needs_read.insert("i32");
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_struct_dec_needs(
    st_name: &str,
    smap: &BTreeMap<&str, &StructDef>,
    visited: &mut BTreeSet<String>,
    needs_read: &mut BTreeSet<&'static str>,
    needs_utf8: &mut bool,
    needs_bits32: &mut bool,
    needs_bits64: &mut bool,
    needs_struct_dec: &mut BTreeSet<String>,
) {
    if !visited.insert(st_name.to_string()) {
        return;
    }
    let Some(st) = smap.get(st_name) else { return };
    for f in &st.fields {
        scan_wire_read_ty(&f.ty, needs_utf8, needs_bits32, needs_bits64, needs_read, needs_struct_dec);
        if let OxiTy::Struct(sub) = &f.ty {
            scan_struct_dec_needs(sub, smap, visited, needs_read, needs_utf8, needs_bits32, needs_bits64, needs_struct_dec);
        }
    }
}

fn scan_wire_write_prim(
    p: &PrimTy,
    needs_bits32: &mut bool,
    needs_bits64: &mut bool,
    needs_write: &mut BTreeSet<&'static str>,
) {
    match p {
        PrimTy::Bool => { needs_write.insert("bool"); }
        PrimTy::I8 => { needs_write.insert("i8"); }
        PrimTy::U8 => { needs_write.insert("u8"); }
        PrimTy::I16 => { needs_write.insert("i16"); }
        PrimTy::U16 => { needs_write.insert("u16"); }
        PrimTy::I32 => { needs_write.insert("i32"); }
        PrimTy::U32 => { needs_write.insert("u32"); }
        PrimTy::I64 => { needs_write.insert("i64"); }
        PrimTy::U64 => { needs_write.insert("u64"); }
        PrimTy::F32 => {
            *needs_bits32 = true;
            needs_write.insert("f32");
        }
        PrimTy::F64 => {
            *needs_bits64 = true;
            needs_write.insert("f64");
        }
    }
}

fn scan_wire_write_ty(
    ty: &OxiTy,
    needs_bits32: &mut bool,
    needs_bits64: &mut bool,
    needs_write: &mut BTreeSet<&'static str>,
    needs_struct_enc: &mut BTreeSet<String>,
) {
    match ty {
        OxiTy::Prim(p) => scan_wire_write_prim(p, needs_bits32, needs_bits64, needs_write),
        OxiTy::Str { .. } => { needs_write.insert("str"); }
        OxiTy::Bytes { .. } => { needs_write.insert("bytes"); }
        OxiTy::Vec { elem, .. } => {
            needs_write.insert("u32");
            scan_wire_write_ty(elem, needs_bits32, needs_bits64, needs_write, needs_struct_enc);
        }
        OxiTy::Option(inner) => {
            needs_write.insert("u8");
            scan_wire_write_ty(inner, needs_bits32, needs_bits64, needs_write, needs_struct_enc);
        }
        OxiTy::Struct(name) => { needs_struct_enc.insert(name.clone()); }
        OxiTy::Enum(_) | OxiTy::Handle(_) => { needs_write.insert("i32"); }
        _ => {}
    }
}

fn scan_struct_enc_needs(
    st_name: &str,
    smap: &BTreeMap<&str, &StructDef>,
    visited: &mut BTreeSet<String>,
    needs_write: &mut BTreeSet<&'static str>,
    needs_bits32: &mut bool,
    needs_bits64: &mut bool,
    needs_struct_enc: &mut BTreeSet<String>,
) {
    if !visited.insert(st_name.to_string()) {
        return;
    }
    let Some(st) = smap.get(st_name) else { return };
    for f in &st.fields {
        scan_wire_write_ty(&f.ty, needs_bits32, needs_bits64, needs_write, needs_struct_enc);
        if let OxiTy::Struct(sub) = &f.ty {
            scan_struct_enc_needs(sub, smap, visited, needs_write, needs_bits32, needs_bits64, needs_struct_enc);
        }
    }
}

fn emit_wire_helpers(
    s: &mut String,
    needs_read: &BTreeSet<&'static str>,
    needs_write: &BTreeSet<&'static str>,
    needs_struct_dec: &BTreeSet<String>,
    needs_struct_enc: &BTreeSet<String>,
    smap: &BTreeMap<&str, &StructDef>,
) {
    if !needs_read.is_empty() || !needs_struct_dec.is_empty() {
        s.push_str("class _Cursor {\n  buf: u8[];\n  pos: i32;\n  constructor(buf: u8[]) {\n    this.buf = buf;\n    this.pos = 0;\n  }\n}\n\n");
    }
    let has_r = |k: &str| needs_read.contains(k);
    let r_u8 = has_r("u8");
    let r_bool = has_r("bool");
    let r_i8 = has_r("i8");
    let r_u16 = has_r("u16");
    let r_i16 = has_r("i16");
    let r_u32 = has_r("u32") || has_r("i32") || has_r("f32") || has_r("str") || has_r("bytes") || has_r("u64") || has_r("i64") || has_r("f64");
    let r_i32 = has_r("i32");
    let r_u64 = has_r("u64") || has_r("i64") || has_r("f64");
    let r_i64 = has_r("i64");
    let r_f32 = has_r("f32");
    let r_f64 = has_r("f64");
    let r_bytes = has_r("bytes");
    let r_str = has_r("str");

    if r_u8 {
        s.push_str("function _rdU8(c: _Cursor): u8 {\n  const v = c.buf[c.pos];\n  c.pos = c.pos + 1;\n  return v;\n}\n\n");
    }
    if r_bool {
        s.push_str("function _rdBool(c: _Cursor): bool {\n  const v = c.buf[c.pos] !== 0u8;\n  c.pos = c.pos + 1;\n  return v;\n}\n\n");
    }
    if r_i8 {
        s.push_str("function _rdI8(c: _Cursor): i8 {\n  const v = c.buf[c.pos].wrapping<i8>();\n  c.pos = c.pos + 1;\n  return v;\n}\n\n");
    }
    if r_u16 {
        s.push_str("function _rdU16(c: _Cursor): u16 {\n  const p = c.pos;\n  const v = ((c.buf[p] as u16) | ((c.buf[p + 1] as u16) << 8u16));\n  c.pos = p + 2;\n  return v;\n}\n\n");
    }
    if r_i16 {
        s.push_str("function _rdI16(c: _Cursor): i16 {\n  const p = c.pos;\n  const v = ((c.buf[p] as u16) | ((c.buf[p + 1] as u16) << 8u16));\n  c.pos = p + 2;\n  return v.wrapping<i16>();\n}\n\n");
    }
    if r_u32 {
        s.push_str("function _rdU32(c: _Cursor): u32 {\n  const p = c.pos;\n  const b0 = c.buf[p] as u32;\n  const b1 = (c.buf[p + 1] as u32) << 8u32;\n  const b2 = (c.buf[p + 2] as u32) << 16u32;\n  const b3 = (c.buf[p + 3] as u32) << 24u32;\n  c.pos = p + 4;\n  return (b0 | b1) | (b2 | b3);\n}\n\n");
    }
    if r_i32 {
        s.push_str("function _rdI32(c: _Cursor): i32 {\n  return _rdU32(c).wrapping<i32>();\n}\n\n");
    }
    if r_u64 {
        s.push_str("function _rdU64(c: _Cursor): u64 {\n  const lo = _rdU32(c) as u64;\n  const hi = (_rdU32(c) as u64) << 32u64;\n  return lo | hi;\n}\n\n");
    }
    if r_i64 {
        s.push_str("function _rdI64(c: _Cursor): i64 {\n  return _rdU64(c).wrapping<i64>();\n}\n\n");
    }
    if r_f32 {
        s.push_str("function _rdF32(c: _Cursor): f32 {\n  return fromBitsF32(_rdU32(c));\n}\n\n");
    }
    if r_f64 {
        s.push_str("function _rdF64(c: _Cursor): f64 {\n  return fromBits(_rdU64(c));\n}\n\n");
    }
    if r_bytes {
        s.push_str("function _rdBytes(c: _Cursor): u8[] {\n  const n = _rdU32(c) as i32;\n  const out = c.buf.slice(c.pos, c.pos + n);\n  c.pos = c.pos + n;\n  return out;\n}\n\n");
    }
    if r_str {
        s.push_str("function _rdStr(c: _Cursor): string {\n  const n = _rdU32(c) as i32;\n  const slice = c.buf.slice(c.pos, c.pos + n);\n  c.pos = c.pos + n;\n  const r = fromUtf8(slice);\n  switch (r.kind) {\n    case \"ok\":\n      return r.value;\n    case \"err\":\n      return \"invalid UTF-8 from a linked crate\";\n  }\n}\n\n");
    }

    for st_name in needs_struct_dec {
        if let Some(st) = smap.get(st_name.as_str()) {
            s.push_str(&format!("function _rdStruct_{st_name}(c: _Cursor): {st_name} {{\n"));
            for (i, f) in st.fields.iter().enumerate() {
                let expr = emit_oxs_wire_read_expr(&f.ty, "c", &format!("f{i}"), s);
                s.push_str(&format!("  const f{i} = {expr};\n"));
            }
            s.push_str("  return {\n");
            for (i, f) in st.fields.iter().enumerate() {
                s.push_str(&format!("    {}: f{i},\n", f.oxs_name));
            }
            s.push_str("  };\n}\n\n");
        }
    }

    let has_w = |k: &str| needs_write.contains(k);
    let w_u8 = has_w("u8");
    let w_bool = has_w("bool");
    let w_i8 = has_w("i8");
    let w_u16 = has_w("u16");
    let w_i16 = has_w("i16");
    let w_u32 = has_w("u32") || has_w("i32") || has_w("f32") || has_w("str") || has_w("bytes") || has_w("u64") || has_w("i64") || has_w("f64");
    let w_i32 = has_w("i32");
    let w_u64 = has_w("u64") || has_w("i64") || has_w("f64");
    let w_i64 = has_w("i64");
    let w_f32 = has_w("f32");
    let w_f64 = has_w("f64");
    let w_bytes = has_w("bytes");
    let w_str = has_w("str");

    if w_u8 {
        s.push_str("function _wrU8(b: u8[], v: u8): void {\n  b.push(v);\n}\n\n");
    }
    if w_bool {
        s.push_str("function _wrBool(b: u8[], v: bool): void {\n  b.push(v ? 1u8 : 0u8);\n}\n\n");
    }
    if w_i8 {
        s.push_str("function _wrI8(b: u8[], v: i8): void {\n  b.push(v.wrapping<u8>());\n}\n\n");
    }
    if w_u16 {
        s.push_str("function _wrU16(b: u8[], v: u16): void {\n  b.push(v.wrapping<u8>());\n  b.push((v >> 8u16).wrapping<u8>());\n}\n\n");
    }
    if w_i16 {
        s.push_str("function _wrI16(b: u8[], v: i16): void {\n  const u = v.wrapping<u16>();\n  b.push(u.wrapping<u8>());\n  b.push((u >> 8u16).wrapping<u8>());\n}\n\n");
    }
    if w_u32 {
        s.push_str("function _wrU32(b: u8[], v: u32): void {\n  b.push(v.wrapping<u8>());\n  b.push((v >> 8u32).wrapping<u8>());\n  b.push((v >> 16u32).wrapping<u8>());\n  b.push((v >> 24u32).wrapping<u8>());\n}\n\n");
    }
    if w_i32 {
        s.push_str("function _wrI32(b: u8[], v: i32): void {\n  _wrU32(b, v.wrapping<u32>());\n}\n\n");
    }
    if w_u64 {
        s.push_str("function _wrU64(b: u8[], v: u64): void {\n  _wrU32(b, v.wrapping<u32>());\n  _wrU32(b, (v >> 32u64).wrapping<u32>());\n}\n\n");
    }
    if w_i64 {
        s.push_str("function _wrI64(b: u8[], v: i64): void {\n  _wrU64(b, v.wrapping<u64>());\n}\n\n");
    }
    if w_f32 {
        s.push_str("function _wrF32(b: u8[], v: f32): void {\n  _wrU32(b, bitsOfF32(v));\n}\n\n");
    }
    if w_f64 {
        s.push_str("function _wrF64(b: u8[], v: f64): void {\n  _wrU64(b, bitsOf(v));\n}\n\n");
    }
    if w_bytes {
        s.push_str("function _wrBytes(b: u8[], v: u8[]): void {\n  _wrU32(b, v.length as u32);\n  for (const x of v) {\n    b.push(x);\n  }\n}\n\n");
    }
    if w_str {
        s.push_str("function _wrStr(b: u8[], v: string): void {\n  _wrU32(b, v.byteLength as u32);\n  for (const x of v.bytes()) {\n    b.push(x);\n  }\n}\n\n");
    }

    for st_name in needs_struct_enc {
        if let Some(st) = smap.get(st_name.as_str()) {
            s.push_str(&format!("function _wrStruct_{st_name}(b: u8[], v: {st_name}): void {{\n"));
            for f in &st.fields {
                emit_oxs_wire_write_stmt(&f.ty, "b", &format!("v.{}", f.oxs_name), s);
            }
            s.push_str("}\n\n");
        }
    }
}

fn emit_oxs_wire_read_expr(ty: &OxiTy, cur: &str, tmp: &str, out_stmts: &mut String) -> String {
    match ty {
        OxiTy::Prim(p) => match p {
            PrimTy::Bool => format!("_rdBool({cur})"),
            PrimTy::I8 => format!("_rdI8({cur})"),
            PrimTy::U8 => format!("_rdU8({cur})"),
            PrimTy::I16 => format!("_rdI16({cur})"),
            PrimTy::U16 => format!("_rdU16({cur})"),
            PrimTy::I32 => format!("_rdI32({cur})"),
            PrimTy::U32 => format!("_rdU32({cur})"),
            PrimTy::I64 => format!("_rdI64({cur})"),
            PrimTy::U64 => format!("_rdU64({cur})"),
            PrimTy::F32 => format!("_rdF32({cur})"),
            PrimTy::F64 => format!("_rdF64({cur})"),
        },
        OxiTy::Str { .. } => format!("_rdStr({cur})"),
        OxiTy::Bytes { .. } => format!("_rdBytes({cur})"),
        OxiTy::Struct(name) => format!("_rdStruct_{name}({cur})"),
        OxiTy::Enum(name) => format!("_rdEnum_{name}(_rdI32({cur}))"),
        OxiTy::Vec { elem, .. } => {
            let ety = elem.oxs_type();
            out_stmts.push_str(&format!("  const {tmp}_n = _rdU32({cur}) as i32;\n"));
            out_stmts.push_str(&format!("  const {tmp}_arr: {ety}[] = [];\n"));
            out_stmts.push_str(&format!("  for (const {tmp}_i of range(0, {tmp}_n)) {{\n"));
            let inner = emit_oxs_wire_read_expr(elem, cur, &format!("{tmp}_el"), out_stmts);
            out_stmts.push_str(&format!("    {tmp}_arr.push({inner});\n  }}\n"));
            format!("{tmp}_arr")
        }
        OxiTy::Option(inner) => {
            let it = ty.oxs_type();
            out_stmts.push_str(&format!("  let {tmp}_opt: {it} = null;\n"));
            out_stmts.push_str(&format!("  if (_rdU8({cur}) !== 0u8) {{\n"));
            let val_e = emit_oxs_wire_read_expr(inner, cur, &format!("{tmp}_v"), out_stmts);
            out_stmts.push_str(&format!("    {tmp}_opt = {val_e};\n  }}\n"));
            format!("{tmp}_opt")
        }
        _ => "0".into(),
    }
}

fn emit_oxs_wire_write_stmt(ty: &OxiTy, buf: &str, expr: &str, s: &mut String) {
    match ty {
        OxiTy::Prim(p) => {
            let f = match p {
                PrimTy::Bool => "_wrBool",
                PrimTy::I8 => "_wrI8",
                PrimTy::U8 => "_wrU8",
                PrimTy::I16 => "_wrI16",
                PrimTy::U16 => "_wrU16",
                PrimTy::I32 => "_wrI32",
                PrimTy::U32 => "_wrU32",
                PrimTy::I64 => "_wrI64",
                PrimTy::U64 => "_wrU64",
                PrimTy::F32 => "_wrF32",
                PrimTy::F64 => "_wrF64",
            };
            s.push_str(&format!("  {f}({buf}, {expr});\n"));
        }
        OxiTy::Str { .. } => s.push_str(&format!("  _wrStr({buf}, {expr});\n")),
        OxiTy::Bytes { .. } => s.push_str(&format!("  _wrBytes({buf}, {expr});\n")),
        OxiTy::Struct(name) => s.push_str(&format!("  _wrStruct_{name}({buf}, {expr});\n")),
        OxiTy::Enum(name) => s.push_str(&format!("  _wrI32({buf}, _wrEnum_{name}({expr}));\n")),
        OxiTy::Vec { elem, .. } => {
            s.push_str(&format!("  _wrU32({buf}, {expr}.length as u32);\n"));
            s.push_str(&format!("  for (const _el of {expr}) {{\n"));
            emit_oxs_wire_write_stmt(elem, buf, "_el", s);
            s.push_str("  }\n");
        }
        OxiTy::Option(inner) => {
            s.push_str(&format!("  if ({expr} === null) {{\n    _wrU8({buf}, 0u8);\n  }} else {{\n    _wrU8({buf}, 1u8);\n"));
            emit_oxs_wire_write_stmt(inner, buf, expr, s);
            s.push_str("  }\n");
        }
        _ => {}
    }
}

fn emit_raw_intrinsics(s: &mut String, f: &FnDef, smap: &BTreeMap<&str, &StructDef>) {
    if !f.concrete_types.is_empty() {
        for p in &f.concrete_types {
            let oxb = format!("{}_{}", f.oxb_name, p.oxs_name());
            let raw = raw_fn_name(&oxb);
            let mut ps = Vec::new();
            for (i, fp) in f.params.iter().enumerate() {
                let sub = subst_tparam(&fp.ty, None, p);
                push_raw_oxs_params(&sub, &format!("p{i}"), smap, &mut ps);
            }
            let r_sub = subst_tparam(&f.ret, None, p);
            let r_oxs = raw_oxs_ret(&r_sub);
            let dummy = raw_dummy_ret(&r_oxs);
            s.push_str(&format!(
                "@intrinsic(\"rust:{oxb}\")\nfunction {raw}({}): {r_oxs} {{\n  {dummy}\n}}\n\n",
                ps.join(", ")
            ));
        }
        return;
    }
    let mut ps = Vec::new();
    if f.self_kind != SelfKind::None {
        ps.push("handle: i32".into());
    }
    for (i, fp) in f.params.iter().enumerate() {
        push_raw_oxs_params(&fp.ty, &format!("p{i}"), smap, &mut ps);
    }
    let r_oxs = raw_oxs_ret(&f.ret);
    let dummy = raw_dummy_ret(&r_oxs);
    s.push_str(&format!(
        "@intrinsic(\"rust:{}\")\nfunction {}({}): {r_oxs} {{\n  {dummy}\n}}\n\n",
        f.oxb_name,
        raw_fn_name(&f.oxb_name),
        ps.join(", ")
    ));
}

fn push_raw_oxs_params(ty: &OxiTy, name: &str, smap: &BTreeMap<&str, &StructDef>, out: &mut Vec<String>) {
    match ty {
        OxiTy::Prim(p) => out.push(format!("{name}: {}", p.oxs_name())),
        OxiTy::Enum(_) | OxiTy::Handle(_) => out.push(format!("{name}: i32")),
        OxiTy::Str { .. } => out.push(format!("{name}: string")),
        OxiTy::Bytes { .. } => out.push(format!("{name}: u8[]")),
        OxiTy::Vec { .. } => out.push(format!("{name}: u8[]")),
        OxiTy::Struct(st_name) => {
            if let Some(st) = smap.get(st_name.as_str()) {
                if st.is_flat_scalar_pass() {
                    for f in &st.fields {
                        push_raw_oxs_params(&f.ty, &format!("{name}_{}", f.oxs_name), smap, out);
                    }
                    return;
                }
            }
            out.push(format!("{name}: u8[]"));
        }
        OxiTy::Option(_) => out.push(format!("{name}: u8[]")),
        OxiTy::Callback { .. } => out.push(format!("{name}: {}", ty.oxs_type())),
        OxiTy::Unit | OxiTy::Result(_) => {}
    }
}

fn raw_oxs_ret(ty: &OxiTy) -> String {
    match ty {
        OxiTy::Unit => "void".into(),
        OxiTy::Prim(p) => p.oxs_name().into(),
        _ => "i32".into(),
    }
}

fn raw_dummy_ret(r_oxs: &str) -> String {
    match r_oxs {
        "void" => "return;".into(),
        "bool" => "return false;".into(),
        "f32" => "return 0.0f32;".into(),
        "f64" => "return 0.0;".into(),
        "i8" | "u8" | "i16" | "u16" | "i32" | "u32" | "i64" | "u64" => format!("return 0{r_oxs};"),
        _ => format!("return 0 as {r_oxs};"),
    }
}

fn emit_oxs_method(s: &mut String, cls: &ClassDef, m: &FnDef, smap: &BTreeMap<&str, &StructDef>) {
    if let Some(doc) = &m.doc {
        s.push_str(&format!("  /// {doc}\n"));
    }
    let params_str = m
        .params
        .iter()
        .map(|p| format!("{}: {}", p.oxs_name, p.ty.oxs_type()))
        .collect::<Vec<_>>()
        .join(", ");
    if m.is_ctor {
        s.push_str(&format!("  constructor({params_str}) {{\n"));
        emit_oxs_call_body(s, m, Some(&cls.name), smap, "    ", true);
        s.push_str("  }\n\n");
        return;
    }
    let static_kw = if m.self_kind == SelfKind::None { "static " } else { "" };
    let ret_str = if m.err_as_nullable && matches!(m.ret, OxiTy::Result(_)) {
        "string | null".to_string()
    } else {
        m.ret.oxs_type()
    };
    s.push_str(&format!("  {static_kw}{}({params_str}): {ret_str} {{\n", m.oxs_name));
    emit_oxs_call_body(s, m, Some(&cls.name), smap, "    ", false);
    s.push_str("  }\n\n");
}

fn emit_oxs_free_fn(s: &mut String, f: &FnDef, smap: &BTreeMap<&str, &StructDef>) {
    if let Some((tp, kind)) = &f.index_generic {
        emit_oxs_index_generic(s, f, tp, *kind);
        return;
    }
    if !f.concrete_types.is_empty() {
        for p in &f.concrete_types {
            let fn_name = format!("{}{}", f.oxs_name, capitalize_first(p.oxs_name()));
            let oxb = format!("{}_{}", f.oxb_name, p.oxs_name());
            let mut sub_fn = f.clone();
            sub_fn.oxs_name = fn_name;
            sub_fn.oxb_name = oxb;
            sub_fn.concrete_types.clear();
            sub_fn.params = f
                .params
                .iter()
                .map(|fp| FnParam {
                    rust_name: fp.rust_name.clone(),
                    oxs_name: fp.oxs_name.clone(),
                    ty: subst_tparam(&fp.ty, None, p),
                })
                .collect();
            sub_fn.ret = subst_tparam(&f.ret, None, p);
            emit_oxs_free_fn(s, &sub_fn, smap);
        }
        return;
    }
    if let Some(doc) = &f.doc {
        s.push_str(&format!("/// {doc}\n"));
    }
    let params_str = f
        .params
        .iter()
        .map(|p| format!("{}: {}", p.oxs_name, p.ty.oxs_type()))
        .collect::<Vec<_>>()
        .join(", ");
    let ret_str = if f.err_as_nullable && matches!(f.ret, OxiTy::Result(_)) {
        "string | null".to_string()
    } else {
        f.ret.oxs_type()
    };
    s.push_str(&format!("export function {}({params_str}): {ret_str} {{\n", f.oxs_name));
    emit_oxs_call_body(s, f, None, smap, "  ", false);
    s.push_str("}\n\n");
}

fn emit_oxs_index_generic(s: &mut String, f: &FnDef, tp: &str, kind: GenericKind) {
    let raw = raw_fn_name(&f.oxb_name);
    if let Some(doc) = &f.doc {
        s.push_str(&format!("/// {doc}\n"));
    }
    match kind {
        GenericKind::SortBy => {
            s.push_str(&format!(
                "export function {}<{tp}>(items: {tp}[], cmp: (a: {tp}, b: {tp}) => i32): {tp}[] {{\n  \
                 const r = {raw}(items.length, (i: i32, j: i32): i32 => cmp(items[i], items[j]));\n  \
                 const c = new _Cursor(takeBytes(r));\n  \
                 const n = _rdU32(c) as i32;\n  \
                 const out: {tp}[] = [];\n  \
                 for (const k of range(0, n)) {{\n    \
                   out.push(items[_rdI32(c)]);\n  \
                 }}\n  \
                 return out;\n\
                 }}\n\n",
                f.oxs_name
            ));
        }
        GenericKind::BinarySearchBy => {
            s.push_str(&format!(
                "export function {}<{tp}>(items: {tp}[], cmp: (item: {tp}) => i32): i32 {{\n  \
                 return {raw}(items.length, (i: i32): i32 => cmp(items[i]));\n\
                 }}\n\n",
                f.oxs_name
            ));
        }
        GenericKind::FilterBy => {
            s.push_str(&format!(
                "export function {}<{tp}>(items: {tp}[], pred: (item: {tp}) => bool): {tp}[] {{\n  \
                 const r = {raw}(items.length, (i: i32): bool => pred(items[i]));\n  \
                 const c = new _Cursor(takeBytes(r));\n  \
                 const n = _rdU32(c) as i32;\n  \
                 const out: {tp}[] = [];\n  \
                 for (const k of range(0, n)) {{\n    \
                   out.push(items[_rdI32(c)]);\n  \
                 }}\n  \
                 return out;\n\
                 }}\n\n",
                f.oxs_name
            ));
        }
        GenericKind::None => {}
    }
}

fn emit_oxs_call_body(
    s: &mut String,
    f: &FnDef,
    self_class: Option<&str>,
    smap: &BTreeMap<&str, &StructDef>,
    ind: &str,
    is_ctor: bool,
) {
    let raw = raw_fn_name(&f.oxb_name);
    let mut call_args = Vec::new();
    if f.self_kind != SelfKind::None {
        call_args.push("this._handle".into());
    }
    for (i, fp) in f.params.iter().enumerate() {
        let p = &fp.oxs_name;
        match &fp.ty {
            OxiTy::Prim(_) | OxiTy::Str { .. } | OxiTy::Bytes { .. } | OxiTy::Callback { .. } => {
                call_args.push(p.clone());
            }
            OxiTy::Enum(en_name) => call_args.push(format!("_wrEnum_{en_name}({p})")),
            OxiTy::Handle(_) => call_args.push(format!("{p}._handle")),
            OxiTy::Vec { elem, .. } => {
                let b = format!("_arg_{i}");
                s.push_str(&format!("{ind}const {b}: u8[] = [];\n"));
                s.push_str(&format!("{ind}_wrU32({b}, {p}.length as u32);\n"));
                s.push_str(&format!("{ind}for (const _el of {p}) {{\n"));
                let mut tmp = String::new();
                emit_oxs_wire_write_stmt(elem, &b, "_el", &mut tmp);
                for l in tmp.lines() {
                    s.push_str(&format!("{ind}  {}\n", l.trim()));
                }
                s.push_str(&format!("{ind}}}\n"));
                call_args.push(b);
            }
            OxiTy::Struct(st_name) => {
                if let Some(st) = smap.get(st_name.as_str()) {
                    if st.is_flat_scalar_pass() {
                        for fld in &st.fields {
                            call_args.push(format!("{p}.{}", fld.oxs_name));
                        }
                        continue;
                    }
                }
                let b = format!("_arg_{i}");
                s.push_str(&format!("{ind}const {b}: u8[] = [];\n"));
                s.push_str(&format!("{ind}_wrStruct_{st_name}({b}, {p});\n"));
                call_args.push(b);
            }
            OxiTy::Option(_) => {
                let b = format!("_arg_{i}");
                s.push_str(&format!("{ind}const {b}: u8[] = [];\n"));
                let mut tmp = String::new();
                emit_oxs_wire_write_stmt(&fp.ty, &b, p, &mut tmp);
                for l in tmp.lines() {
                    s.push_str(&format!("{ind}{}\n", l.trim()));
                }
                call_args.push(b);
            }
            OxiTy::Unit | OxiTy::Result(_) => {}
        }
    }

    let call_expr = format!("{raw}({})", call_args.join(", "));
    if is_ctor {
        s.push_str(&format!("{ind}this._handle = {call_expr};\n"));
        return;
    }

    match &f.ret {
        OxiTy::Unit => s.push_str(&format!("{ind}{call_expr};\n")),
        OxiTy::Prim(_) => s.push_str(&format!("{ind}return {call_expr};\n")),
        OxiTy::Enum(en_name) => s.push_str(&format!("{ind}return _rdEnum_{en_name}({call_expr});\n")),
        OxiTy::Handle(cls) => {
            s.push_str(&format!("{ind}const _h = {call_expr};\n"));
            s.push_str(&format!("{ind}return new {cls}(new _OxiHandleToken(), _h);\n"));
        }
        OxiTy::Str { .. } => s.push_str(&format!("{ind}return takeText({call_expr});\n")),
        OxiTy::Bytes { .. } => s.push_str(&format!("{ind}return takeBytes({call_expr});\n")),
        OxiTy::Struct(_) | OxiTy::Vec { .. } => {
            s.push_str(&format!("{ind}const _r = {call_expr};\n"));
            let val = emit_oxs_decode_value(&f.ret, "_r", self_class, ind, s);
            s.push_str(&format!("{ind}return {val};\n"));
        }
        OxiTy::Option(inner) => {
            s.push_str(&format!("{ind}const _r = {call_expr};\n"));
            if let OxiTy::Handle(cls) = &**inner {
                s.push_str(&format!("{ind}if (_r === 0) {{\n{ind}  return null;\n{ind}}}\n"));
                s.push_str(&format!("{ind}return new {cls}(new _OxiHandleToken(), _r);\n"));
            } else {
                s.push_str(&format!("{ind}if (_r === noneCode()) {{\n{ind}  return null;\n{ind}}}\n"));
                let val = emit_oxs_decode_value(inner, "_r", self_class, ind, s);
                s.push_str(&format!("{ind}return {val};\n"));
            }
        }
        OxiTy::Result(inner) => {
            s.push_str(&format!("{ind}const _r = {call_expr};\n"));
            if f.err_as_nullable && matches!(&**inner, OxiTy::Unit) {
                s.push_str(&format!("{ind}if (_r < 0) {{\n{ind}  return errText(_r);\n{ind}}}\n{ind}return null;\n"));
                return;
            }
            if let OxiTy::Option(opt_inner) = &**inner {
                if let OxiTy::Handle(cls) = &**opt_inner {
                    s.push_str(&format!("{ind}if (_r === noneCode()) {{\n{ind}  return Ok(null);\n{ind}}}\n"));
                    s.push_str(&format!("{ind}if (_r < 0) {{\n{ind}  return Err(errText(_r));\n{ind}}}\n"));
                    s.push_str(&format!("{ind}return Ok(new {cls}(new _OxiHandleToken(), _r));\n"));
                } else {
                    s.push_str(&format!("{ind}if (_r === noneCode()) {{\n{ind}  return Ok(null);\n{ind}}}\n"));
                    s.push_str(&format!("{ind}if (_r < 0) {{\n{ind}  return Err(errText(_r));\n{ind}}}\n"));
                    let val = emit_oxs_decode_value(opt_inner, "_r", self_class, ind, s);
                    s.push_str(&format!("{ind}return Ok({val});\n"));
                }
            } else {
                s.push_str(&format!("{ind}if (_r < 0) {{\n{ind}  return Err(errText(_r));\n{ind}}}\n"));
                let val = emit_oxs_decode_value(inner, "_r", self_class, ind, s);
                s.push_str(&format!("{ind}return Ok({val});\n"));
            }
        }
        OxiTy::Callback { .. } => {}
    }
}

fn emit_oxs_decode_value(
    ty: &OxiTy,
    rvar: &str,
    _self_class: Option<&str>,
    ind: &str,
    s: &mut String,
) -> String {
    match ty {
        OxiTy::Unit => "true".into(),
        OxiTy::Prim(PrimTy::Bool) => format!("{rvar} === 1"),
        OxiTy::Prim(p) => {
            s.push_str(&format!("{ind}const _c = new _Cursor(takeBytes({rvar}));\n"));
            let mut tmp = String::new();
            let e = emit_oxs_wire_read_expr(&OxiTy::Prim(p.clone()), "_c", "_v", &mut tmp);
            for l in tmp.lines() {
                s.push_str(&format!("{ind}{}\n", l.trim()));
            }
            e
        }
        OxiTy::Handle(cls) => format!("new {cls}(new _OxiHandleToken(), {rvar})"),
        OxiTy::Str { .. } => format!("takeText({rvar})"),
        OxiTy::Bytes { .. } => format!("takeBytes({rvar})"),
        OxiTy::Struct(_) | OxiTy::Vec { .. } | OxiTy::Enum(_) => {
            s.push_str(&format!("{ind}const _c = new _Cursor(takeBytes({rvar}));\n"));
            let mut tmp = String::new();
            let e = emit_oxs_wire_read_expr(ty, "_c", "_v", &mut tmp);
            for l in tmp.lines() {
                s.push_str(&format!("{ind}{}\n", l.trim()));
            }
            e
        }
        _ => format!("{rvar}"),
    }
}

fn capitalize_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        None => String::new(),
        Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
    }
}
