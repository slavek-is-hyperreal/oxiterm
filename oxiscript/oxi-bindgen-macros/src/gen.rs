//! Code generation for `#[oxi::module]` and standalone `#[oxi::export]`.

use std::collections::{BTreeMap, BTreeSet};

use oxi_bindgen_schema::{
    analyze_fn, analyze_module, is_oxi_attr, parse_export_attr, parse_module_attr, to_snake_case,
    ClassDef, EnumDef, ExportSpecModel, FnDef, IrTySpec, ModuleSchema, OxiTy, PrimTy, SelfKind,
    StructDef, TypeEnv,
};
use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote};
use syn::{ImplItem, Item, ItemFn, ItemMod, LitStr};

pub fn expand_module(attr: TokenStream, item: TokenStream) -> TokenStream {
    let mattr = match parse_module_attr(attr) {
        Ok(a) => a,
        Err(e) => return e.to_compile_error(),
    };
    let mut item_mod: ItemMod = match syn::parse2(item) {
        Ok(m) => m,
        Err(e) => return e.to_compile_error(),
    };
    let schema = match analyze_module(&item_mod, &mattr) {
        Ok(s) => s,
        Err(e) => return e.to_compile_error(),
    };

    if let Some((_, ref mut items)) = item_mod.content {
        strip_oxi_attrs(items);
        let generated = emit_module_glue(&schema);
        items.push(syn::Item::Verbatim(generated));
    }

    quote! { #item_mod }
}

pub fn expand_standalone_export(attr: TokenStream, item: TokenStream) -> TokenStream {
    let eattr = match parse_export_attr(attr) {
        Ok(a) => a,
        Err(e) => return e.to_compile_error(),
    };
    let mut f: ItemFn = match syn::parse2(item) {
        Ok(f) => f,
        Err(e) => return e.to_compile_error(),
    };
    f.attrs.retain(|a| !is_oxi_attr(a, "export") && !is_oxi_attr(a, "constructor"));
    let empty = BTreeSet::new();
    let env = TypeEnv {
        self_class: None,
        structs: &empty,
        enums: &empty,
        classes: &empty,
        generic_tparam: None,
    };
    let prefix = eattr.krate_override.as_deref().unwrap_or("local");
    let def = match analyze_fn(&f.sig, &f.attrs, &eattr, prefix, None, env) {
        Ok(d) => d,
        Err(e) => return e.to_compile_error(),
    };
    let smap = BTreeMap::new();
    let glue = emit_fn_glue(&def, None, &smap);
    quote! {
        #f
        #glue
    }
}

fn strip_oxi_attrs(items: &mut [Item]) {
    let strip = |attrs: &mut Vec<syn::Attribute>| {
        attrs.retain(|a| !is_oxi_attr(a, "export") && !is_oxi_attr(a, "constructor"));
    };
    for item in items {
        match item {
            Item::Struct(s) => strip(&mut s.attrs),
            Item::Enum(e) => strip(&mut e.attrs),
            Item::Fn(f) => strip(&mut f.attrs),
            Item::Impl(imp) => {
                strip(&mut imp.attrs);
                for it in &mut imp.items {
                    if let ImplItem::Fn(m) = it {
                        strip(&mut m.attrs);
                    }
                }
            }
            _ => {}
        }
    }
}

fn emit_module_glue(schema: &ModuleSchema) -> TokenStream {
    let smap = schema.struct_map();
    let mut tokens = TokenStream::new();

    for st in &schema.structs {
        tokens.extend(emit_struct_wire(st));
    }
    for en in &schema.enums {
        tokens.extend(emit_enum_helpers(en));
    }
    for cls in &schema.classes {
        tokens.extend(emit_class_glue(&schema.name, cls, &smap));
    }
    for f in &schema.functions {
        tokens.extend(emit_fn_glue(f, None, &smap));
    }

    let shim_lit = LitStr::new(&schema.oxs_shim(&schema.name), Span::call_site());
    let specs = schema.export_specs(&schema.name);
    let meta_items: Vec<TokenStream> = specs.iter().map(emit_export_meta).collect();

    tokens.extend(quote! {
        #[allow(dead_code)]
        pub const OXS_SHIM: &str = #shim_lit;

        #[allow(dead_code)]
        pub const OXS_EXPORTS: &[oxi_bindgen::meta::ExportMeta] = &[
            #(#meta_items),*
        ];
    });
    tokens
}

fn emit_export_meta(spec: &ExportSpecModel) -> TokenStream {
    let field = LitStr::new(&spec.field, Span::call_site());
    let params: Vec<TokenStream> = spec.params.iter().map(emit_meta_ty).collect();
    let ret = emit_meta_ty(&spec.ret);
    quote! {
        oxi_bindgen::meta::ExportMeta {
            field: #field,
            params: &[#(#params),*],
            ret: #ret,
        }
    }
}

fn emit_meta_ty(ty: &IrTySpec) -> TokenStream {
    match ty {
        IrTySpec::Void => quote! { oxi_bindgen::meta::MetaTy::Void },
        IrTySpec::Prim(p) => {
            let v = format_ident!("{}", p.rt_ty_variant());
            quote! { oxi_bindgen::meta::MetaTy::#v }
        }
        IrTySpec::Str => quote! { oxi_bindgen::meta::MetaTy::Str },
        IrTySpec::Bytes => quote! { oxi_bindgen::meta::MetaTy::Bytes },
        IrTySpec::Array(elem) => {
            let e = emit_meta_ty(elem);
            quote! { oxi_bindgen::meta::MetaTy::Array(&#e) }
        }
        IrTySpec::Fn(ps, rs) => {
            let p_toks: Vec<TokenStream> = ps.iter().map(emit_meta_ty).collect();
            let r_toks: Vec<TokenStream> = rs.iter().map(emit_meta_ty).collect();
            quote! { oxi_bindgen::meta::MetaTy::Fn(&[#(#p_toks),*], &[#(#r_toks),*]) }
        }
    }
}

fn emit_struct_wire(st: &StructDef) -> TokenStream {
    let name = format_ident!("{}", st.name);
    let writes: Vec<TokenStream> = st
        .fields
        .iter()
        .map(|f| {
            let id = format_ident!("{}", f.rust_name);
            quote! { oxi_bindgen::OxiWire::write_wire(&self.#id, w); }
        })
        .collect();
    let reads: Vec<TokenStream> = st
        .fields
        .iter()
        .map(|f| {
            let id = format_ident!("{}", f.rust_name);
            quote! { #id: oxi_bindgen::OxiWire::read_wire(r), }
        })
        .collect();
    quote! {
        impl oxi_bindgen::OxiWire for #name {
            fn write_wire(&self, w: &mut oxi_bindgen::WireWriter) {
                #(#writes)*
            }
            fn read_wire(r: &mut oxi_bindgen::WireReader<'_>) -> Self {
                Self { #(#reads)* }
            }
        }
    }
}

fn emit_enum_helpers(en: &EnumDef) -> TokenStream {
    let name = format_ident!("{}", en.name);
    let from_arms: Vec<TokenStream> = en
        .variants
        .iter()
        .map(|(v, _)| {
            let vid = format_ident!("{v}");
            quote! { x if x == #name::#vid as i32 => #name::#vid, }
        })
        .collect();
    let into_arms: Vec<TokenStream> = en
        .variants
        .iter()
        .map(|(v, _)| {
            let vid = format_ident!("{v}");
            quote! { #name::#vid => #name::#vid as i32, }
        })
        .collect();
    quote! {
        impl oxi_bindgen::OxiWire for #name {
            fn write_wire(&self, w: &mut oxi_bindgen::WireWriter) {
                let disc: i32 = match *self { #(#into_arms)* };
                w.write_i32(disc);
            }
            fn read_wire(r: &mut oxi_bindgen::WireReader<'_>) -> Self {
                let raw = r.read_i32();
                match raw {
                    #(#from_arms)*
                    _ => panic!("oxi-bindgen: invalid enum discriminant"),
                }
            }
        }
    }
}

fn emit_class_glue(mod_name: &str, cls: &ClassDef, smap: &BTreeMap<&str, &StructDef>) -> TokenStream {
    let cls_ident = format_ident!("{}", cls.name);
    let prefix = to_snake_case(mod_name);
    let cname = to_snake_case(&cls.name);
    let table_ident = format_ident!("__OXI_TABLE_{}", cname.to_ascii_uppercase());
    let drop_fn = format_ident!("oxb_{}_{}_drop", prefix, cname);
    let live_fn = format_ident!("oxb_{}_{}_live", prefix, cname);

    let mut out = quote! {
        static #table_ident: oxi_bindgen::HandleTable<#cls_ident> = oxi_bindgen::HandleTable::new();

        impl oxi_bindgen::OxiHandle for #cls_ident {
            fn into_handle(self) -> i32 {
                #table_ident.insert(self)
            }
            fn with_handle<R>(handle: i32, f: impl FnOnce(&Self) -> R) -> R {
                #table_ident.with(handle, f)
            }
            fn with_handle_mut<R>(handle: i32, f: impl FnOnce(&mut Self) -> R) -> R {
                #table_ident.with_mut(handle, f)
            }
        }

        #[cfg_attr(target_arch = "wasm32", no_mangle)]
        pub unsafe extern "C" fn #drop_fn(handle: i32) -> i32 {
            #table_ident.drop_handle(handle)
        }

        #[cfg_attr(target_arch = "wasm32", no_mangle)]
        pub unsafe extern "C" fn #live_fn() -> i32 {
            #table_ident.live_count()
        }
    };

    for m in &cls.methods {
        out.extend(emit_fn_glue(m, Some(&cls.name), smap));
    }
    out
}

fn emit_fn_glue(
    f: &FnDef,
    self_class: Option<&str>,
    smap: &BTreeMap<&str, &StructDef>,
) -> TokenStream {
    if !f.concrete_types.is_empty() {
        let mut out = TokenStream::new();
        let tparam = f.index_generic.as_ref().map_or("T", |x| x.0.as_str());
        for p in &f.concrete_types {
            let mut sub = f.clone();
            sub.oxb_name = format!("{}_{}", f.oxb_name, p.oxs_name());
            sub.concrete_types.clear();
            sub.params = f
                .params
                .iter()
                .map(|fp| oxi_bindgen_schema::FnParam {
                    rust_name: fp.rust_name.clone(),
                    oxs_name: fp.oxs_name.clone(),
                    ty: subst_tparam_ty(&fp.ty, tparam, p),
                })
                .collect();
            sub.ret = subst_tparam_ty(&f.ret, tparam, p);
            out.extend(emit_one_fn_glue(&sub, self_class, smap, Some(p)));
        }
        return out;
    }
    emit_one_fn_glue(f, self_class, smap, None)
}

fn subst_tparam_ty(ty: &OxiTy, tparam: &str, p: &PrimTy) -> OxiTy {
    match ty {
        OxiTy::Struct(n) if n == tparam || n == "T" => OxiTy::Prim(p.clone()),
        OxiTy::Vec { elem, borrowed, oxi_borrowed } => OxiTy::Vec {
            elem: Box::new(subst_tparam_ty(elem, tparam, p)),
            borrowed: *borrowed,
            oxi_borrowed: *oxi_borrowed,
        },
        OxiTy::Option(i) => OxiTy::Option(Box::new(subst_tparam_ty(i, tparam, p))),
        OxiTy::Result(i) => OxiTy::Result(Box::new(subst_tparam_ty(i, tparam, p))),
        other => other.clone(),
    }
}

fn ffi_ty_tokens(p: &PrimTy) -> TokenStream {
    match p.ffi_rust_ty() {
        "i64" => quote! { i64 },
        "u64" => quote! { u64 },
        "f32" => quote! { f32 },
        "f64" => quote! { f64 },
        _ => quote! { i32 },
    }
}

fn rust_ty_tokens(p: &PrimTy) -> TokenStream {
    let id = format_ident!("{}", p.rust_ty());
    quote! { #id }
}

fn emit_one_fn_glue(
    f: &FnDef,
    self_class: Option<&str>,
    smap: &BTreeMap<&str, &StructDef>,
    turbofish: Option<&PrimTy>,
) -> TokenStream {
    let oxb_ident = format_ident!("{}", f.oxb_name);
    let rust_fn_ident = format_ident!("{}", f.rust_name);

    let mut ffi_params: Vec<TokenStream> = Vec::new();
    let mut pre_stmts: Vec<TokenStream> = Vec::new();
    let mut call_args: Vec<TokenStream> = Vec::new();

    if f.oxi_token != oxi_bindgen_schema::OxiTokenKind::None {
        pre_stmts.push(quote! {
            #[allow(unused_mut)]
            let mut __oxi = unsafe { oxi_bindgen::Oxi::new_root() };
        });
        match f.oxi_token {
            oxi_bindgen_schema::OxiTokenKind::Shared => call_args.push(quote! { &__oxi }),
            oxi_bindgen_schema::OxiTokenKind::Mut => call_args.push(quote! { &mut __oxi }),
            oxi_bindgen_schema::OxiTokenKind::None => {}
        }
    }

    if f.self_kind != SelfKind::None {
        ffi_params.push(quote! { __self_handle: i32 });
    }

    for (i, fp) in f.params.iter().enumerate() {
        let p_var = format_ident!("__arg_{i}");
        emit_param_marshal(i, &p_var, &fp.ty, smap, &mut ffi_params, &mut pre_stmts);
        call_args.push(quote! { #p_var });
    }

    let inner_call = if let Some(cls_name) = self_class {
        let cls_id = format_ident!("{cls_name}");
        match f.self_kind {
            SelfKind::None => quote! { #cls_id::#rust_fn_ident(#(#call_args),*) },
            SelfKind::Ref => quote! {
                <#cls_id as oxi_bindgen::OxiHandle>::with_handle(__self_handle, |__self| {
                    __self.#rust_fn_ident(#(#call_args),*)
                })
            },
            SelfKind::Mut => quote! {
                <#cls_id as oxi_bindgen::OxiHandle>::with_handle_mut(__self_handle, |__self| {
                    __self.#rust_fn_ident(#(#call_args),*)
                })
            },
        }
    } else if let Some(tp) = turbofish {
        let ttok = rust_ty_tokens(tp);
        quote! { #rust_fn_ident::<#ttok>(#(#call_args),*) }
    } else {
        quote! { #rust_fn_ident(#(#call_args),*) }
    };

    let (ret_ty_tok, ret_expr) = emit_ret_marshal(&f.ret, &inner_call);

    quote! {
        #[allow(
            clippy::missing_safety_doc,
            clippy::too_many_lines,
            clippy::needless_pass_by_value,
            clippy::doc_markdown,
            clippy::cast_possible_wrap,
            clippy::cast_lossless
        )]
        #[cfg_attr(target_arch = "wasm32", no_mangle)]
        pub unsafe extern "C" fn #oxb_ident(#(#ffi_params),*) -> #ret_ty_tok {
            #(#pre_stmts)*
            #ret_expr
        }
    }
}

#[allow(clippy::too_many_lines)]
fn emit_param_marshal(
    idx: usize,
    out_var: &syn::Ident,
    ty: &OxiTy,
    smap: &BTreeMap<&str, &StructDef>,
    ffi_params: &mut Vec<TokenStream>,
    pre_stmts: &mut Vec<TokenStream>,
) {
    match ty {
        OxiTy::Prim(p) => {
            let p_in = format_ident!("__p_{idx}");
            let fty = ffi_ty_tokens(p);
            ffi_params.push(quote! { #p_in: #fty });
            let conv = match p {
                PrimTy::Bool => quote! { #p_in != 0 },
                PrimTy::I8 | PrimTy::U8 | PrimTy::I16 | PrimTy::U16 | PrimTy::U32 => {
                    let rt = rust_ty_tokens(p);
                    quote! { #p_in as #rt }
                }
                _ => quote! { #p_in },
            };
            pre_stmts.push(quote! { let #out_var = #conv; });
        }
        OxiTy::Enum(en_name) => {
            let p_in = format_ident!("__p_{idx}");
            let en_id = format_ident!("{en_name}");
            ffi_params.push(quote! { #p_in: i32 });
            pre_stmts.push(quote! {
                let mut __ew = oxi_bindgen::WireWriter::new();
                __ew.write_i32(#p_in);
                let __eb = __ew.finish();
                let #out_var = <#en_id as oxi_bindgen::OxiWire>::read_wire(&mut oxi_bindgen::WireReader::new(&__eb));
            });
        }
        OxiTy::Handle(_) => {
            let p_in = format_ident!("__p_{idx}");
            ffi_params.push(quote! { #p_in: i32 });
            pre_stmts.push(quote! { let #out_var = #p_in; });
        }
        OxiTy::Str { borrowed, oxi_borrowed } => {
            let ptr = format_ident!("__p_{idx}_ptr");
            let len = format_ident!("__p_{idx}_len");
            ffi_params.push(quote! { #ptr: u32, #len: u32 });
            if *oxi_borrowed {
                pre_stmts.push(quote! {
                    let #out_var = unsafe { __oxi.str(#ptr, #len) };
                });
            } else if *borrowed {
                pre_stmts.push(quote! {
                    let #out_var: &str = unsafe { oxi_bindgen::rt::raw_str(#ptr, #len) };
                });
            } else {
                pre_stmts.push(quote! {
                    let #out_var = oxi_bindgen::__private::String::from(unsafe { oxi_bindgen::rt::raw_str(#ptr, #len) });
                });
            }
        }
        OxiTy::Bytes { borrowed, oxi_borrowed } => {
            let ptr = format_ident!("__p_{idx}_ptr");
            let len = format_ident!("__p_{idx}_len");
            ffi_params.push(quote! { #ptr: u32, #len: u32 });
            if *oxi_borrowed {
                pre_stmts.push(quote! {
                    let #out_var = unsafe { __oxi.bytes(#ptr, #len) };
                });
            } else if *borrowed {
                pre_stmts.push(quote! {
                    let #out_var: &[u8] = unsafe { oxi_bindgen::rt::raw_bytes(#ptr, #len) };
                });
            } else {
                pre_stmts.push(quote! {
                    let #out_var = unsafe { oxi_bindgen::rt::raw_bytes(#ptr, #len) }.to_vec();
                });
            }
        }
        OxiTy::Vec { elem, borrowed: _, oxi_borrowed: _ } => {
            let ptr = format_ident!("__p_{idx}_ptr");
            let len = format_ident!("__p_{idx}_len");
            ffi_params.push(quote! { #ptr: u32, #len: u32 });
            let et = rust_wire_elem_ty(elem);
            pre_stmts.push(quote! {
                let __wire_b = unsafe { oxi_bindgen::rt::raw_bytes(#ptr, #len) };
                let #out_var = <oxi_bindgen::__private::Vec<#et> as oxi_bindgen::OxiWire>::read_wire(
                    &mut oxi_bindgen::WireReader::new(__wire_b)
                );
            });
        }
        OxiTy::Struct(st_name) => {
            let st_id = format_ident!("{st_name}");
            if let Some(st) = smap.get(st_name.as_str()) {
                if st.is_flat_scalar_pass() {
                    let mut field_inits = Vec::new();
                    for (fi, fld) in st.fields.iter().enumerate() {
                        if let OxiTy::Prim(p) = &fld.ty {
                            let p_in = format_ident!("__p_{idx}_{fi}");
                            let fty = ffi_ty_tokens(p);
                            ffi_params.push(quote! { #p_in: #fty });
                            let f_id = format_ident!("{}", fld.rust_name);
                            let conv = match p {
                                PrimTy::Bool => quote! { #p_in != 0 },
                                PrimTy::I8 | PrimTy::U8 | PrimTy::I16 | PrimTy::U16 | PrimTy::U32 => {
                                    let rt = rust_ty_tokens(p);
                                    quote! { #p_in as #rt }
                                }
                                _ => quote! { #p_in },
                            };
                            field_inits.push(quote! { #f_id: #conv });
                        }
                    }
                    pre_stmts.push(quote! {
                        let #out_var = #st_id { #(#field_inits),* };
                    });
                    return;
                }
            }
            let ptr = format_ident!("__p_{idx}_ptr");
            let len = format_ident!("__p_{idx}_len");
            ffi_params.push(quote! { #ptr: u32, #len: u32 });
            pre_stmts.push(quote! {
                let __wire_b = unsafe { oxi_bindgen::rt::raw_bytes(#ptr, #len) };
                let #out_var = <#st_id as oxi_bindgen::OxiWire>::read_wire(
                    &mut oxi_bindgen::WireReader::new(__wire_b)
                );
            });
        }
        OxiTy::Option(inner) => {
            let ptr = format_ident!("__p_{idx}_ptr");
            let len = format_ident!("__p_{idx}_len");
            ffi_params.push(quote! { #ptr: u32, #len: u32 });
            let it = rust_wire_elem_ty(inner);
            pre_stmts.push(quote! {
                let __wire_b = unsafe { oxi_bindgen::rt::raw_bytes(#ptr, #len) };
                let #out_var = <Option<#it> as oxi_bindgen::OxiWire>::read_wire(
                    &mut oxi_bindgen::WireReader::new(__wire_b)
                );
            });
        }
        OxiTy::Callback { .. } => {
            let p_in = format_ident!("__p_{idx}");
            let scope = format_ident!("__p_{idx}_scope");
            ffi_params.push(quote! { #p_in: u32 });
            // the handle borrows a local of this wrapper: a bridge function that asks for `OxiFn<'static, ..>` does
            // not compile, so safe code cannot keep a closure beyond the call (BA-IR2-02)
            pre_stmts.push(quote! {
                let #scope = ();
                let #out_var = unsafe { oxi_bindgen::OxiFn::from_raw_scoped(&#scope, #p_in) };
            });
        }
        OxiTy::Unit | OxiTy::Result(_) => {}
    }
}

fn rust_wire_elem_ty(ty: &OxiTy) -> TokenStream {
    match ty {
        OxiTy::Prim(p) => rust_ty_tokens(p),
        OxiTy::Str { .. } => quote! { oxi_bindgen::__private::String },
        OxiTy::Bytes { .. } => quote! { oxi_bindgen::__private::Vec<u8> },
        OxiTy::Vec { elem, .. } => {
            let e = rust_wire_elem_ty(elem);
            quote! { oxi_bindgen::__private::Vec<#e> }
        }
        OxiTy::Option(inner) => {
            let e = rust_wire_elem_ty(inner);
            quote! { core::option::Option<#e> }
        }
        OxiTy::Struct(n) | OxiTy::Enum(n) => {
            let id = format_ident!("{n}");
            quote! { #id }
        }
        _ => quote! { i32 },
    }
}

fn emit_ret_marshal(ty: &OxiTy, call_expr: &TokenStream) -> (TokenStream, TokenStream) {
    match ty {
        OxiTy::Unit | OxiTy::Callback { .. } => (quote! { () }, quote! { #call_expr; }),
        OxiTy::Prim(p) => {
            let rty = ffi_ty_tokens(p);
            let conv = match p {
                PrimTy::Bool | PrimTy::I8 | PrimTy::U8 | PrimTy::I16 | PrimTy::U16 | PrimTy::U32 => {
                    quote! { (#call_expr) as i32 }
                }
                _ => quote! { #call_expr },
            };
            (rty, conv)
        }
        OxiTy::Enum(_) => (quote! { i32 }, quote! { (#call_expr) as i32 }),
        OxiTy::Handle(_) => (
            quote! { i32 },
            quote! { oxi_bindgen::OxiHandle::into_handle(#call_expr) },
        ),
        OxiTy::Str { .. } => (
            quote! { i32 },
            quote! { oxi_bindgen::rt::ret_ok_string(#call_expr.into()) },
        ),
        OxiTy::Bytes { .. } => (
            quote! { i32 },
            quote! { oxi_bindgen::rt::ret_ok_bytes(#call_expr.into()) },
        ),
        OxiTy::Vec { .. } | OxiTy::Struct(_) => (
            quote! { i32 },
            quote! {
                let __res = #call_expr;
                oxi_bindgen::rt::ret_wire(&__res)
            },
        ),
        OxiTy::Option(inner) => {
            let body = match &**inner {
                OxiTy::Handle(_) => quote! { oxi_bindgen::rt::ret_opt_handle(#call_expr) },
                OxiTy::Str { .. } => quote! { oxi_bindgen::rt::ret_opt_string(#call_expr) },
                OxiTy::Bytes { .. } => quote! { oxi_bindgen::rt::ret_opt_bytes(#call_expr) },
                _ => quote! {
                    let __res = #call_expr;
                    oxi_bindgen::rt::ret_opt_wire(__res.as_ref())
                },
            };
            (quote! { i32 }, body)
        }
        OxiTy::Result(inner) => {
            let body = match &**inner {
                OxiTy::Unit => quote! { oxi_bindgen::rt::ret_res_unit(#call_expr) },
                OxiTy::Prim(PrimTy::Bool) => quote! { oxi_bindgen::rt::ret_res_bool(#call_expr) },
                OxiTy::Handle(_) => quote! { oxi_bindgen::rt::ret_res_handle(#call_expr) },
                OxiTy::Str { .. } => quote! { oxi_bindgen::rt::ret_res_string(#call_expr) },
                OxiTy::Bytes { .. } => quote! { oxi_bindgen::rt::ret_res_bytes(#call_expr) },
                OxiTy::Option(opt_in) => match &**opt_in {
                    OxiTy::Handle(_) => quote! { oxi_bindgen::rt::ret_res_opt_handle(#call_expr) },
                    OxiTy::Str { .. } => quote! { oxi_bindgen::rt::ret_res_opt_string(#call_expr) },
                    OxiTy::Bytes { .. } => quote! { oxi_bindgen::rt::ret_res_opt_bytes(#call_expr) },
                    _ => quote! { oxi_bindgen::rt::ret_res_opt_wire(#call_expr) },
                },
                _ => quote! { oxi_bindgen::rt::ret_res_wire(#call_expr) },
            };
            (quote! { i32 }, body)
        }
    }
}
