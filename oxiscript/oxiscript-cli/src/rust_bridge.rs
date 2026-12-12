//! Local Rust crates (`rust:./crates/<name>`) and inline `rust function` blocks (Stage 8.N part 3a).
//!
//! Architectural boundary for parallel work (`oxi-bindgen`): [`RustCrateInspector`] produces
//! [`LocalCrateSpec`] (function signatures, bridge `oxb_u_*` symbols, trust-model audit metadata,
//! and generated OxiScript shim text). Replacing [`SynCrateInspector`] with an `oxi-bindgen`-backed
//! inspector requires no changes to `oxiscript-check`, `oxiscript-lower`, or `oxiscript-wasm`.

use crate::project::{read_regular, MAX_SOURCE_BYTES};
use crate::report::{Diag, Pos, Range, SlashPath};
use crate::rust_bridge_tpl::{
    bridge_cargo_toml, cargo_cwd, find_bundled, inline_cargo_toml, materialize_vendor,
    workspace_cargo_toml, write_if_changed,
};
use oxiscript_check::user_bridge_symbol;
use oxiscript_ir::{Sig as IrSig, Ty as IrTy};
use oxiscript_syntax::{parse as parse_oxs, FileId, ItemKind, Span, TypeExpr, TypeExprKind};
use oxiscript_wasm::CustomRuntime;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

/// Supported primitive/buffer/string types across the 8.N part 3a Rust <-> OxiScript boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoundaryVal {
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
    Bytes,
}

impl BoundaryVal {
    fn oxs_name(self) -> &'static str {
        match self {
            BoundaryVal::Bool => "bool",
            BoundaryVal::I8 => "i8",
            BoundaryVal::I16 => "i16",
            BoundaryVal::I32 => "i32",
            BoundaryVal::I64 => "i64",
            BoundaryVal::U8 => "u8",
            BoundaryVal::U16 => "u16",
            BoundaryVal::U32 => "u32",
            BoundaryVal::U64 => "u64",
            BoundaryVal::F32 => "f32",
            BoundaryVal::F64 => "f64",
            BoundaryVal::Str => "string",
            BoundaryVal::Bytes => "u8[]",
        }
    }

    fn rust_owned_ty(self) -> &'static str {
        match self {
            BoundaryVal::Bool => "bool",
            BoundaryVal::I8 => "i8",
            BoundaryVal::I16 => "i16",
            BoundaryVal::I32 => "i32",
            BoundaryVal::I64 => "i64",
            BoundaryVal::U8 => "u8",
            BoundaryVal::U16 => "u16",
            BoundaryVal::U32 => "u32",
            BoundaryVal::U64 => "u64",
            BoundaryVal::F32 => "f32",
            BoundaryVal::F64 => "f64",
            BoundaryVal::Str => "String",
            BoundaryVal::Bytes => "Vec<u8>",
        }
    }

    fn ir_ty(self) -> IrTy {
        match self {
            BoundaryVal::Bool => IrTy::Bool,
            BoundaryVal::I8 => IrTy::I8,
            BoundaryVal::I16 => IrTy::I16,
            BoundaryVal::I32 => IrTy::I32,
            BoundaryVal::I64 => IrTy::I64,
            BoundaryVal::U8 => IrTy::U8,
            BoundaryVal::U16 => IrTy::U16,
            BoundaryVal::U32 => IrTy::U32,
            BoundaryVal::U64 => IrTy::U64,
            BoundaryVal::F32 => IrTy::F32,
            BoundaryVal::F64 => IrTy::F64,
            BoundaryVal::Str => IrTy::Str,
            BoundaryVal::Bytes => IrTy::Array(Box::new(IrTy::U8)),
        }
    }

    fn from_name(s: &str) -> Option<Self> {
        Some(match s {
            "bool" => BoundaryVal::Bool,
            "i8" => BoundaryVal::I8,
            "i16" => BoundaryVal::I16,
            "i32" => BoundaryVal::I32,
            "i64" => BoundaryVal::I64,
            "u8" => BoundaryVal::U8,
            "u16" => BoundaryVal::U16,
            "u32" => BoundaryVal::U32,
            "u64" => BoundaryVal::U64,
            "f32" => BoundaryVal::F32,
            "f64" => BoundaryVal::F64,
            _ => return None,
        })
    }
}

/// How a Rust function expects a `BoundaryVal` parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamPass {
    Scalar,
    RefStr,
    OwnedStr,
    RefBytes,
    OwnedBytes,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BoundaryRet {
    Void,
    Val(BoundaryVal),
    Result(Option<BoundaryVal>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalParamSpec {
    pub name: String,
    pub ty: BoundaryVal,
    pub pass: ParamPass,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalFnSpec {
    pub rust_name: String,
    pub params: Vec<LocalParamSpec>,
    pub ret: BoundaryRet,
    pub bridge_symbol: String,
    pub doc: Option<String>,
}

/// Public Rust item / export in a local crate that could not be mapped onto the OxiScript boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedExport {
    pub name: String,
    pub line: u32,
    pub reason: String,
}

#[derive(Clone, Debug, Default)]
pub struct CrateAudit {
    pub pkg_name: String,
    pub pkg_version: String,
    pub has_build_script: bool,
    pub proc_macros: Vec<String>,
    /// Names of the linked packages with `unsafe` (or an unknown verdict), vetted ones included.
    pub unsafe_crates: Vec<String>,
    pub dep_summaries: Vec<String>,
    /// Every package that links into the module, with its `unsafe` verdict (`rust_audit`, BA-8N3-06).
    pub pkgs: Vec<crate::rust_audit::PkgAudit>,
}

#[derive(Clone, Debug)]
pub struct LocalCrateSpec {
    /// Specifier without `rust:` (e.g. `"./crates/greeter"`).
    pub spec: String,
    pub pkg_name: String,
    /// Canonical crate root inside the project root.
    pub dir: PathBuf,
    pub fns: Vec<LocalFnSpec>,
    pub skipped: Vec<SkippedExport>,
    pub shim_oxs: String,
    pub cargo_toml: String,
    pub cargo_lock: String,
    pub rs_sources: Vec<(String, String)>,
    pub audit: CrateAudit,
}

/// Minimal seam between the OxiScript toolchain and Rust binding generation.
/// `SynCrateInspector` implements this for Stage 8.N part 3a; a future `oxi-bindgen`
/// backend swaps only behind this trait without altering the linker or IR boundary.
pub trait RustCrateInspector {
    fn inspect_local_crate(&self, spec: &str, canon_root: &Path) -> Result<LocalCrateSpec, String>;
}

pub struct SynCrateInspector;

#[derive(Clone, Debug)]
pub struct InlineRustFn {
    pub file_display: String,
    pub fn_name: String,
    pub fn_span: Span,
    pub body_span: Span,
    pub body_code: String,
    pub params: Vec<LocalParamSpec>,
    pub ret: BoundaryRet,
    pub bridge_symbol: String,
}

#[derive(Clone, Debug)]
struct InlineMapEntry {
    fn_name: String,
    file_display: String,
    fn_span: Span,
    rs_fn_start: usize,
    rs_fn_end: usize,
    rs_body_start: usize,
    rs_body_end: usize,
    oxs_body_content_lo: u32,
}

// ---------------------------------------------------------------------------
// Path confinement & crate filesystem audit
// ---------------------------------------------------------------------------

/// Resolve `rust:./crates/<name>` (or `./crates/<name>`) strictly inside `canon_root`.
/// Rejects absolute paths, `..`, backslashes, colons, empty segments, and symlinks leaving `canon_root`.
pub fn resolve_local_crate_dir(spec: &str, canon_root: &Path) -> Result<PathBuf, String> {
    let rel = spec.strip_prefix("rust:").unwrap_or(spec);
    if rel.is_empty()
        || !rel.starts_with("./")
        || rel.starts_with(".//")
        || rel.contains('\\')
        || rel.contains(':')
        || rel.contains('\0')
    {
        return Err(format!(
            "local crate path `{spec}` must be a relative path starting with `./` inside the project root"
        ));
    }
    let trimmed = rel.strip_prefix("./").unwrap_or(rel);
    if trimmed.is_empty() || trimmed.split('/').any(|s| s.is_empty() || s == ".." || s == ".") {
        return Err(format!(
            "local crate path `{spec}` cannot contain empty segments, `.`, or `..`"
        ));
    }
    let mut cur = canon_root.to_path_buf();
    for seg in Path::new(trimmed).components() {
        match seg {
            Component::Normal(s) => {
                cur.push(s);
                if cur.exists() || cur.symlink_metadata().is_ok() {
                    let step = fs::canonicalize(&cur).map_err(|e| {
                        format!("cannot resolve local crate path `{spec}`: {e}")
                    })?;
                    if !step.starts_with(canon_root) {
                        return Err(format!(
                            "local crate `{spec}` resolves through a symlink outside the project root"
                        ));
                    }
                    cur = step;
                }
            }
            _ => {
                return Err(format!(
                    "local crate path `{spec}` leaves or escapes the project root"
                ));
            }
        }
    }
    let md = fs::symlink_metadata(&cur)
        .map_err(|_| format!("local crate `{spec}` does not exist at `{}`", cur.display()))?;
    if !md.is_dir() {
        return Err(format!("local crate `{spec}` is not a directory"));
    }
    let canon = fs::canonicalize(&cur)
        .map_err(|e| format!("cannot canonicalize local crate `{spec}`: {e}"))?;
    if !canon.starts_with(canon_root) || canon == canon_root {
        return Err(format!(
            "local crate `{spec}` must reside in a subdirectory inside the project root"
        ));
    }
    Ok(canon)
}

fn check_confined_regular_file(
    path: &Path,
    crate_root: &Path,
    proj_root: &Path,
    label: &str,
) -> Result<(PathBuf, String), String> {
    let sm = fs::symlink_metadata(path).map_err(|_| format!("missing `{label}` in local crate"))?;
    if sm.file_type().is_symlink() {
        let target = fs::canonicalize(path)
            .map_err(|e| format!("cannot resolve symlink `{label}`: {e}"))?;
        if !target.starts_with(crate_root) || !target.starts_with(proj_root) {
            return Err(format!(
                "`{label}` is a symlink pointing outside the local crate or project root"
            ));
        }
    }
    let canon = fs::canonicalize(path).map_err(|e| format!("cannot resolve `{label}`: {e}"))?;
    if !canon.starts_with(crate_root) || !canon.starts_with(proj_root) {
        return Err(format!("`{label}` resolves outside the project root"));
    }
    let content = read_regular(&canon, MAX_SOURCE_BYTES).map_err(|e| {
        let s = match e {
            crate::project::ReadError::Skipped(s)
            | crate::project::ReadError::Failed(s)
            | crate::project::ReadError::TooLarge(s)
            | crate::project::ReadError::NotUtf8(s) => s,
        };
        format!("{label}: {s}")
    })?;
    Ok((canon, content))
}

fn collect_crate_rs_files(
    dir: &Path,
    crate_root: &Path,
    proj_root: &Path,
    out: &mut Vec<(String, String)>,
) -> Result<(), String> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| format!("cannot read `{}`: {e}", dir.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    entries.sort();
    for p in entries {
        let sm = fs::symlink_metadata(&p)
            .map_err(|e| format!("cannot inspect `{}`: {e}", p.display()))?;
        let target = fs::canonicalize(&p)
            .map_err(|e| format!("cannot resolve `{}`: {e}", p.display()))?;
        if !target.starts_with(crate_root) || !target.starts_with(proj_root) {
            return Err(format!(
                "path `{}` inside local crate escapes the crate or project root",
                p.strip_prefix(crate_root).unwrap_or(&p).slash()
            ));
        }
        if sm.is_dir() {
            collect_crate_rs_files(&target, crate_root, proj_root, out)?;
        } else if target.extension().and_then(|s| s.to_str()) == Some("rs") {
            let rel = target.strip_prefix(crate_root).unwrap_or(&target).slash();
            let text = read_regular(&target, MAX_SOURCE_BYTES).map_err(|e| {
                let s = match e {
                    crate::project::ReadError::Skipped(s)
                    | crate::project::ReadError::Failed(s)
                    | crate::project::ReadError::TooLarge(s)
                    | crate::project::ReadError::NotUtf8(s) => s,
                };
                format!("{rel}: {s}")
            })?;
            out.push((rel, text));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Syn type & signature mapping
// ---------------------------------------------------------------------------

fn last_segment_name(p: &syn::Path) -> Option<&syn::PathSegment> {
    p.segments.last()
}

fn path_matches(p: &syn::Path, full: &[&str], short: &str) -> bool {
    let segs: Vec<String> = p.segments.iter().map(|s| s.ident.to_string()).collect();
    if segs.len() == 1 {
        segs[0] == short
    } else {
        segs.iter().map(String::as_str).collect::<Vec<_>>() == full
    }
}

fn parse_rust_val_type(ty: &syn::Type, is_param: bool) -> Result<(BoundaryVal, ParamPass), String> {
    match ty {
        syn::Type::Reference(r) if r.mutability.is_none() => {
            if !is_param {
                return Err("return types must own `String` or `Vec<u8>`, not borrowed references".to_string());
            }
            match &*r.elem {
                syn::Type::Path(tp) if tp.qself.is_none() && tp.path.is_ident("str") => {
                    Ok((BoundaryVal::Str, ParamPass::RefStr))
                }
                syn::Type::Slice(sl) => match &*sl.elem {
                    syn::Type::Path(tp) if tp.qself.is_none() && tp.path.is_ident("u8") => {
                        Ok((BoundaryVal::Bytes, ParamPass::RefBytes))
                    }
                    _ => Err("only `&[u8]` slices are supported on the Rust boundary".to_string()),
                },
                _ => Err("borrowed parameters must be `&str` or `&[u8]`".to_string()),
            }
        }
        syn::Type::Path(tp) if tp.qself.is_none() => {
            if let Some(ident) = tp.path.get_ident() {
                let s = ident.to_string();
                if let Some(bv) = BoundaryVal::from_name(&s) {
                    return Ok((bv, ParamPass::Scalar));
                }
                if s == "String" {
                    return Ok((BoundaryVal::Str, ParamPass::OwnedStr));
                }
            }
            if path_matches(&tp.path, &["alloc", "string", "String"], "String")
                || path_matches(&tp.path, &["std", "string", "String"], "String")
            {
                return Ok((BoundaryVal::Str, ParamPass::OwnedStr));
            }
            if path_matches(&tp.path, &["alloc", "vec", "Vec"], "Vec")
                || path_matches(&tp.path, &["std", "vec", "Vec"], "Vec")
            {
                if let Some(seg) = last_segment_name(&tp.path) {
                    if let syn::PathArguments::AngleBracketed(args) = &seg.arguments {
                        if args.args.len() == 1 {
                            if let syn::GenericArgument::Type(syn::Type::Path(inner)) = &args.args[0] {
                                if inner.qself.is_none() && inner.path.is_ident("u8") {
                                    return Ok((BoundaryVal::Bytes, ParamPass::OwnedBytes));
                                }
                            }
                        }
                    }
                }
                return Err("only `Vec<u8>` is supported on the Rust boundary".to_string());
            }
            Err(format!("unsupported type `{}` on Rust boundary", quote_type_name(ty)))
        }
        _ => Err(format!("unsupported type `{}` on Rust boundary", quote_type_name(ty))),
    }
}

fn quote_type_name(ty: &syn::Type) -> String {
    match ty {
        syn::Type::Path(tp) => tp
            .path
            .segments
            .iter()
            .map(|s| s.ident.to_string())
            .collect::<Vec<_>>()
            .join("::"),
        syn::Type::Reference(r) => {
            if r.mutability.is_some() {
                format!("&mut {}", quote_type_name(&r.elem))
            } else {
                format!("&{}", quote_type_name(&r.elem))
            }
        }
        syn::Type::Slice(s) => format!("[{}]", quote_type_name(&s.elem)),
        syn::Type::Tuple(t) if t.elems.is_empty() => "()".to_string(),
        syn::Type::Tuple(_) => "tuple".to_string(),
        _ => "<type>".to_string(),
    }
}

fn is_unit_type(ty: &syn::Type) -> bool {
    matches!(ty, syn::Type::Tuple(t) if t.elems.is_empty())
}

fn parse_rust_ret(ret: &syn::ReturnType) -> Result<BoundaryRet, String> {
    let ty = match ret {
        syn::ReturnType::Default => return Ok(BoundaryRet::Void),
        syn::ReturnType::Type(_, ty) => &**ty,
    };
    if is_unit_type(ty) {
        return Ok(BoundaryRet::Void);
    }
    if let syn::Type::Path(tp) = ty {
        if tp.qself.is_none()
            && (path_matches(&tp.path, &["core", "result", "Result"], "Result")
                || path_matches(&tp.path, &["std", "result", "Result"], "Result"))
        {
            let seg = last_segment_name(&tp.path).expect("segment");
            if let syn::PathArguments::AngleBracketed(args) = &seg.arguments {
                if args.args.len() == 2 {
                    if let (
                        syn::GenericArgument::Type(ok_ty),
                        syn::GenericArgument::Type(err_ty),
                    ) = (&args.args[0], &args.args[1])
                    {
                        let (err_bv, _) = parse_rust_val_type(err_ty, false)?;
                        if err_bv != BoundaryVal::Str {
                            return Err("`Result` error type on the Rust boundary must be `String`".to_string());
                        }
                        if is_unit_type(ok_ty) {
                            return Ok(BoundaryRet::Result(None));
                        }
                        let (ok_bv, _) = parse_rust_val_type(ok_ty, false)?;
                        return Ok(BoundaryRet::Result(Some(ok_bv)));
                    }
                }
            }
            return Err("`Result` must be `Result<T, String>`".to_string());
        }
    }
    let (bv, _) = parse_rust_val_type(ty, false)?;
    Ok(BoundaryRet::Val(bv))
}

fn has_raw_export_attr(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("no_mangle") || a.path().is_ident("export_name")
    })
}

fn extract_doc_lines(attrs: &[syn::Attribute]) -> Option<String> {
    let mut lines = Vec::new();
    for a in attrs {
        if a.path().is_ident("doc") {
            if let syn::Meta::NameValue(nv) = &a.meta {
                if let syn::Expr::Lit(el) = &nv.value {
                    if let syn::Lit::Str(s) = &el.lit {
                        lines.push(s.value().trim().to_string());
                    }
                }
            }
        }
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

impl RustCrateInspector for SynCrateInspector {
    fn inspect_local_crate(&self, spec: &str, canon_root: &Path) -> Result<LocalCrateSpec, String> {
        let dir = resolve_local_crate_dir(spec, canon_root)?;
        let (_, cargo_toml) =
            check_confined_regular_file(&dir.join("Cargo.toml"), &dir, canon_root, "Cargo.toml")?;
        let (_, cargo_lock) =
            check_confined_regular_file(&dir.join("Cargo.lock"), &dir, canon_root, "Cargo.lock")
                .map_err(|e| {
                    format!("{e} (local crates require a committed Cargo.lock for deterministic offline builds)")
                })?;

        let manifest: toml::Table = cargo_toml
            .parse()
            .map_err(|e| format!("invalid `Cargo.toml` in `{spec}`: {e}"))?;
        let pkg = manifest
            .get("package")
            .and_then(toml::Value::as_table)
            .ok_or_else(|| format!("`Cargo.toml` in `{spec}` is missing `[package]`"))?;
        let pkg_name = pkg
            .get("name")
            .and_then(toml::Value::as_str)
            .ok_or_else(|| format!("`Cargo.toml` in `{spec}` needs string `[package].name`"))?
            .to_string();
        let pkg_version = pkg
            .get("version")
            .and_then(toml::Value::as_str)
            .unwrap_or("0.0.0")
            .to_string();

        if let Some(lib_tbl) = manifest.get("lib").and_then(toml::Value::as_table) {
            if let Some(cts) = lib_tbl.get("crate-type").and_then(toml::Value::as_array) {
                let has_rlib = cts.iter().any(|v| v.as_str() == Some("rlib"));
                if !has_rlib {
                    return Err(format!(
                        "`{spec}/Cargo.toml` `[lib].crate-type` must include `\"rlib\"`"
                    ));
                }
            }
            if let Some(lib_path) = lib_tbl.get("path").and_then(toml::Value::as_str) {
                if lib_path != "src/lib.rs" {
                    return Err(format!(
                        "`{spec}/Cargo.toml` custom `[lib].path` (`{lib_path}`) is not supported; use `src/lib.rs`"
                    ));
                }
            }
        }

        if let Some(build_val) = pkg.get("build") {
            if let Some(bpath) = build_val.as_str() {
                if bpath.starts_with('/') || bpath.contains("..") || bpath.contains('\\') {
                    return Err(format!(
                        "`{spec}/Cargo.toml` `[package].build` path `{bpath}` cannot leave crate root"
                    ));
                }
                let _ = check_confined_regular_file(&dir.join(bpath), &dir, canon_root, bpath)?;
            }
        }
        if dir.join("build.rs").exists() || dir.join("build.rs").symlink_metadata().is_ok() {
            let _ = check_confined_regular_file(&dir.join("build.rs"), &dir, canon_root, "build.rs")?;
        }

        let (_, lib_src) =
            check_confined_regular_file(&dir.join("src/lib.rs"), &dir, canon_root, "src/lib.rs")?;
        let mut rs_sources = Vec::new();
        collect_crate_rs_files(&dir.join("src"), &dir, canon_root, &mut rs_sources)?;

        // Audit metadata & lockfile strictly offline (`--locked --offline`)
        let audit = inspect_cargo_metadata(&dir, &pkg_name, &pkg_version, &cargo_lock, spec)?;

        // Parse src/lib.rs with syn
        let parsed = syn::parse_file(&lib_src).map_err(|e| {
            let pos = e.span().start();
            format!("{spec}/src/lib.rs:{}:{}: Rust syntax error: {e}", pos.line, pos.column + 1)
        })?;

        let mut fns = Vec::new();
        let mut skipped = Vec::new();
        for item in &parsed.items {
            let syn::Item::Fn(f) = item else { continue };
            let name = f.sig.ident.to_string();
            let line = f.sig.ident.span().start().line as u32;
            if has_raw_export_attr(&f.attrs) {
                return Err(format!(
                    "export `{name}` at {spec}/src/lib.rs:{line} has raw ABI attributes (`#[no_mangle]`/`#[export_name]`) without a matching OxiScript declaration; expose a plain `pub fn {name}(...)` instead"
                ));
            }
            if !matches!(f.vis, syn::Visibility::Public(_)) {
                continue;
            }
            if !f.sig.generics.params.is_empty()
                || f.sig.asyncness.is_some()
                || f.sig.unsafety.is_some()
                || f.sig.abi.is_some()
                || f.sig.variadic.is_some()
            {
                skipped.push(SkippedExport {
                    name,
                    line,
                    reason: "generics, `unsafe`, `async`, `extern`, and variadic signatures are not supported across the OxiScript boundary".to_string(),
                });
                continue;
            }
            let mut params = Vec::new();
            let mut bad_param: Option<String> = None;
            for (idx, arg) in f.sig.inputs.iter().enumerate() {
                match arg {
                    syn::FnArg::Receiver(_) => {
                        bad_param = Some("methods taking `self` are not supported".to_string());
                        break;
                    }
                    syn::FnArg::Typed(pt) => {
                        let pname = match &*pt.pat {
                            syn::Pat::Ident(pi) => pi.ident.to_string(),
                            _ => format!("p{idx}"),
                        };
                        match parse_rust_val_type(&pt.ty, true) {
                            Ok((bv, pass)) => params.push(LocalParamSpec {
                                name: pname,
                                ty: bv,
                                pass,
                            }),
                            Err(why) => {
                                bad_param = Some(format!("parameter `{pname}`: {why}"));
                                break;
                            }
                        }
                    }
                }
            }
            if let Some(why) = bad_param {
                skipped.push(SkippedExport { name, line, reason: why });
                continue;
            }
            let ret = match parse_rust_ret(&f.sig.output) {
                Ok(r) => r,
                Err(why) => {
                    skipped.push(SkippedExport { name, line, reason: why });
                    continue;
                }
            };
            let norm_spec = spec.strip_prefix("rust:").unwrap_or(spec);
            let sym = user_bridge_symbol(norm_spec, &name);
            fns.push(LocalFnSpec {
                rust_name: name,
                params,
                ret,
                bridge_symbol: sym,
                doc: extract_doc_lines(&f.attrs),
            });
        }

        // BA-8N3-07: raw symbol attributes anywhere in the crate (submodule, impl, static, macro body, `cfg_attr`,
        // `#[unsafe(no_mangle)]`), not only on top-level functions of lib.rs. `link_section` does not export a
        // symbol, it only counts as unsafe in the audit.
        for (rel, src) in &rs_sources {
            if let Ok(scan) = crate::rust_audit::scan_source(src) {
                if let Some((line, attr)) = scan.symbol_attrs.iter().find(|(_, a)| *a != "link_section") {
                    return Err(format!(
                        "{spec}/{rel}:{line} has the raw symbol attribute `#[{attr}]`, which would export a symbol of the crate's choosing into the program's module; expose plain `pub fn`s from src/lib.rs instead"
                    ));
                }
            }
        }

        if fns.is_empty() {
            if let Some(first) = skipped.first() {
                return Err(format!(
                    "`{spec}` exports `{}` at src/lib.rs:{}, which has no matching OxiScript declaration ({}); expose at least one `pub fn` using numbers, bool, &str/String, &[u8]/Vec<u8>, or Result<T, String>",
                    first.name, first.line, first.reason
                ));
            }
            return Err(format!(
                "`{spec}/src/lib.rs` exports no public boundary functions"
            ));
        }

        let shim_oxs = generate_local_shim_oxs(spec, &fns);
        Ok(LocalCrateSpec {
            spec: spec.strip_prefix("rust:").unwrap_or(spec).to_string(),
            pkg_name,
            dir,
            fns,
            skipped,
            shim_oxs,
            cargo_toml,
            cargo_lock,
            rs_sources,
            audit,
        })
    }
}

fn inspect_cargo_metadata(
    crate_dir: &Path,
    pkg_name: &str,
    pkg_version: &str,
    cargo_lock: &str,
    spec: &str,
) -> Result<CrateAudit, String> {
    let out = Command::new("cargo")
        .current_dir(cargo_cwd())
        .arg("metadata")
        .arg("--manifest-path")
        .arg(crate_dir.join("Cargo.toml"))
        .arg("--locked")
        .arg("--offline")
        .arg("--filter-platform")
        .arg("wasm32-unknown-unknown")
        .arg("--format-version")
        .arg("1")
        .env("CARGO_NET_OFFLINE", "true")
        .output()
        .map_err(|e| format!("failed to run `cargo metadata` for `{spec}`: {e}"))?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let msg = stderr.trim();
        return Err(format!(
            "`cargo metadata --locked --offline` failed for `{spec}` (ensure `Cargo.lock` matches `Cargo.toml` and dependencies are cached offline): {msg}"
        ));
    }

    let meta: serde_json::Value = serde_json::from_slice(&out.stdout)
        .map_err(|e| format!("invalid JSON from `cargo metadata` for `{spec}`: {e}"))?;
    let mut audit = CrateAudit {
        pkg_name: pkg_name.to_string(),
        pkg_version: pkg_version.to_string(),
        ..CrateAudit::default()
    };

    // BA-8N3-06: the `unsafe` verdict per package of the graph that links (token walk, see `rust_audit`)
    let cache = rust_cache_root().ok().map(|r| r.join("audit-v1"));
    audit.pkgs = crate::rust_audit::audit_graph(&meta, pkg_name, &crate::rust_audit::lock_checksums(cargo_lock), cache.as_deref());
    audit.unsafe_crates = crate::rust_audit::unsafe_names(&audit.pkgs.iter().collect::<Vec<_>>());

    if let Some(pkgs) = meta.get("packages").and_then(serde_json::Value::as_array) {
        for p in pkgs {
            let name = p.get("name").and_then(serde_json::Value::as_str).unwrap_or("");
            let ver = p.get("version").and_then(serde_json::Value::as_str).unwrap_or("");
            if name.is_empty() {
                continue;
            }
            if name != pkg_name {
                audit.dep_summaries.push(format!("{name} {ver}"));
            }
            if let Some(targets) = p.get("targets").and_then(serde_json::Value::as_array) {
                for t in targets {
                    let Some(kinds) = t.get("kind").and_then(serde_json::Value::as_array) else {
                        continue;
                    };
                    for k in kinds.iter().filter_map(serde_json::Value::as_str) {
                        if k == "custom-build" {
                            audit.has_build_script = true;
                        } else if k == "proc-macro" && !audit.proc_macros.iter().any(|m| m == name) {
                            audit.proc_macros.push(name.to_string());
                        }
                    }
                }
            }
        }
    }
    audit.dep_summaries.sort();
    audit.dep_summaries.dedup();
    audit.proc_macros.sort();
    audit.proc_macros.dedup();
    Ok(audit)
}

// ---------------------------------------------------------------------------
// OxiScript shim generation for local crates
// ---------------------------------------------------------------------------

fn oxs_take_cast(val: BoundaryVal, var: &str) -> String {
    match val {
        BoundaryVal::Bool => format!("{var} !== 0"),
        BoundaryVal::I32 | BoundaryVal::I64 | BoundaryVal::F32 | BoundaryVal::F64 => {
            var.to_string()
        }
        BoundaryVal::I8 | BoundaryVal::I16 | BoundaryVal::U8 | BoundaryVal::U16 | BoundaryVal::U32 => {
            format!("{var}.wrapping<{}>()", val.oxs_name())
        }
        BoundaryVal::U64 => format!("{var}.wrapping<u64>()"),
        BoundaryVal::Str | BoundaryVal::Bytes => unreachable!(),
    }
}

fn generate_local_shim_oxs(spec: &str, fns: &[LocalFnSpec]) -> String {
    let mut s = format!(
        "// Generated OxiScript shim for local Rust crate `{spec}` (8.N part 3a).\nimport {{ fromUtf8 }} from \"std/string\";\n\n"
    );
    s.push_str("@intrinsic(\"rust:oxb_take\")\nfunction rawTake(out: u8[]): i32 {\n  return 0;\n}\n\n");
    s.push_str("@intrinsic(\"rust:oxb_take_i32\")\nfunction rawTakeI32(): i32 {\n  return 0;\n}\n\n");
    s.push_str("@intrinsic(\"rust:oxb_take_i64\")\nfunction rawTakeI64(): i64 {\n  return 0i64;\n}\n\n");
    s.push_str("@intrinsic(\"rust:oxb_take_f32\")\nfunction rawTakeF32(): f32 {\n  return 0.0f32;\n}\n\n");
    s.push_str("@intrinsic(\"rust:oxb_take_f64\")\nfunction rawTakeF64(): f64 {\n  return 0.0;\n}\n\n");
    s.push_str("@intrinsic(\"array_new_u8\")\nfunction newBytes(len: i32): u8[] {\n  return [];\n}\n\n");
    s.push_str("function takeBytes(n: i32): u8[] {\n  const buf = newBytes(n);\n  rawTake(buf);\n  return buf;\n}\n\n");
    s.push_str("function takeText(n: i32): string {\n  const r = fromUtf8(takeBytes(n));\n  switch (r.kind) {\n    case \"ok\":\n      return r.value;\n    case \"err\":\n      return \"invalid UTF-8 from a linked crate\";\n  }\n}\n\n");
    s.push_str("function errText(code: i32): string {\n  return takeText(-(code + 1));\n}\n\n");

    for (idx, f) in fns.iter().enumerate() {
        let mut p_sig = Vec::new();
        let mut p_call = Vec::new();
        for (pi, p) in f.params.iter().enumerate() {
            p_sig.push(format!("p{pi}: {}", p.ty.oxs_name()));
            p_call.push(format!("p{pi}"));
        }
        let params_str = p_sig.join(", ");
        let call_args = p_call.join(", ");
        let (raw_ret_ty, raw_default) = match &f.ret {
            BoundaryRet::Void => ("void", ""),
            BoundaryRet::Val(BoundaryVal::Str | BoundaryVal::Bytes) | BoundaryRet::Result(_) => {
                ("i32", "  return 0;\n")
            }
            BoundaryRet::Val(bv) => (
                bv.oxs_name(),
                match bv {
                    BoundaryVal::Bool => "  return false;\n",
                    BoundaryVal::I8 => "  return 0i8;\n",
                    BoundaryVal::I16 => "  return 0i16;\n",
                    BoundaryVal::I32 => "  return 0;\n",
                    BoundaryVal::I64 => "  return 0i64;\n",
                    BoundaryVal::U8 => "  return 0u8;\n",
                    BoundaryVal::U16 => "  return 0u16;\n",
                    BoundaryVal::U32 => "  return 0u32;\n",
                    BoundaryVal::U64 => "  return 0u64;\n",
                    BoundaryVal::F32 => "  return 0.0f32;\n",
                    BoundaryVal::F64 => "  return 0.0;\n",
                    BoundaryVal::Str | BoundaryVal::Bytes => unreachable!(),
                },
            ),
        };
        let _ = writeln!(s, "@intrinsic(\"rust:{}\")", f.bridge_symbol);
        let _ = writeln!(s, "function raw_{idx}({params_str}): {raw_ret_ty} {{\n{raw_default}}}\n");

        if let Some(doc) = &f.doc {
            for line in doc.lines() {
                let _ = writeln!(s, "/// {line}");
            }
        }
        let exp_ret = match &f.ret {
            BoundaryRet::Void => "void".to_string(),
            BoundaryRet::Val(bv) => bv.oxs_name().to_string(),
            BoundaryRet::Result(None) => "Result<void, string>".to_string(),
            BoundaryRet::Result(Some(bv)) => format!("Result<{}, string>", bv.oxs_name()),
        };
        let _ = writeln!(s, "export function {}({params_str}): {exp_ret} {{", f.rust_name);
        match &f.ret {
            BoundaryRet::Void => {
                let _ = writeln!(s, "  raw_{idx}({call_args});");
            }
            BoundaryRet::Val(BoundaryVal::Str) => {
                let _ = writeln!(s, "  return takeText(raw_{idx}({call_args}));");
            }
            BoundaryRet::Val(BoundaryVal::Bytes) => {
                let _ = writeln!(s, "  return takeBytes(raw_{idx}({call_args}));");
            }
            BoundaryRet::Val(_) => {
                let _ = writeln!(s, "  return raw_{idx}({call_args});");
            }
            BoundaryRet::Result(None) => {
                let _ = writeln!(s, "  const r = raw_{idx}({call_args});");
                s.push_str("  if (r < 0) {\n    return Err(errText(r));\n  }\n  return Ok();\n");
            }
            BoundaryRet::Result(Some(BoundaryVal::Str)) => {
                let _ = writeln!(s, "  const r = raw_{idx}({call_args});");
                s.push_str("  if (r < 0) {\n    return Err(errText(r));\n  }\n  return Ok(takeText(r));\n");
            }
            BoundaryRet::Result(Some(BoundaryVal::Bytes)) => {
                let _ = writeln!(s, "  const r = raw_{idx}({call_args});");
                s.push_str("  if (r < 0) {\n    return Err(errText(r));\n  }\n  return Ok(takeBytes(r));\n");
            }
            BoundaryRet::Result(Some(ok_bv)) => {
                let _ = writeln!(s, "  const r = raw_{idx}({call_args});");
                s.push_str("  if (r < 0) {\n    return Err(errText(r));\n  }\n");
                let raw_expr = match ok_bv {
                    BoundaryVal::Bool
                    | BoundaryVal::I8
                    | BoundaryVal::I16
                    | BoundaryVal::I32
                    | BoundaryVal::U8
                    | BoundaryVal::U16
                    | BoundaryVal::U32 => "rawTakeI32()",
                    BoundaryVal::I64 | BoundaryVal::U64 => "rawTakeI64()",
                    BoundaryVal::F32 => "rawTakeF32()",
                    BoundaryVal::F64 => "rawTakeF64()",
                    BoundaryVal::Str | BoundaryVal::Bytes => unreachable!(),
                };
                let _ = writeln!(s, "  const v = {raw_expr};");
                let _ = writeln!(s, "  return Ok({});", oxs_take_cast(*ok_bv, "v"));
            }
        }
        s.push_str("}\n\n");
    }
    s
}

// ---------------------------------------------------------------------------
// Inline `rust function` extraction from `.oxs` sources
// ---------------------------------------------------------------------------

fn oxs_type_to_boundary_val(t: &TypeExpr) -> Option<BoundaryVal> {
    match &t.kind {
        TypeExprKind::Path { segments, args } if segments.len() == 1 && args.is_empty() => {
            match segments[0].name.as_str() {
                "bool" => Some(BoundaryVal::Bool),
                "string" => Some(BoundaryVal::Str),
                other => BoundaryVal::from_name(other),
            }
        }
        TypeExprKind::Path { segments, args }
            if segments.len() == 1 && segments[0].name == "Array" && args.len() == 1 =>
        {
            match oxs_type_to_boundary_val(&args[0]) {
                Some(BoundaryVal::U8) => Some(BoundaryVal::Bytes),
                _ => None,
            }
        }
        TypeExprKind::Array(inner) => match oxs_type_to_boundary_val(inner) {
            Some(BoundaryVal::U8) => Some(BoundaryVal::Bytes),
            _ => None,
        },
        TypeExprKind::Paren(inner) => oxs_type_to_boundary_val(inner),
        _ => None,
    }
}

fn oxs_ret_to_boundary(ret: Option<&TypeExpr>) -> Option<BoundaryRet> {
    let Some(t) = ret else {
        return Some(BoundaryRet::Void);
    };
    match &t.kind {
        TypeExprKind::Path { segments, args } if segments.len() == 1 && args.is_empty() => {
            if segments[0].name == "void" {
                return Some(BoundaryRet::Void);
            }
            oxs_type_to_boundary_val(t).map(BoundaryRet::Val)
        }
        TypeExprKind::Path { segments, args }
            if segments.len() == 1 && segments[0].name == "Result" && args.len() == 2 =>
        {
            if oxs_type_to_boundary_val(&args[1]) != Some(BoundaryVal::Str) {
                return None;
            }
            let ok_is_void = matches!(
                &args[0].kind,
                TypeExprKind::Path { segments, args: a }
                    if segments.len() == 1 && segments[0].name == "void" && a.is_empty()
            );
            if ok_is_void {
                return Some(BoundaryRet::Result(None));
            }
            oxs_type_to_boundary_val(&args[0]).map(|v| BoundaryRet::Result(Some(v)))
        }
        _ => oxs_type_to_boundary_val(t).map(BoundaryRet::Val),
    }
}

/// Extract all top-level inline `rust function` declarations from checked user `.oxs` modules.
pub fn extract_inline_rust_fns_from_run(run: &crate::project::Run) -> Vec<InlineRustFn> {
    let user_mods: Vec<(String, String, String)> = run
        .checked
        .modules
        .iter()
        .zip(run.files.iter())
        .filter(|(m, _)| !m.is_std)
        .map(|(m, f)| (m.name.clone(), f.display.clone(), f.src.clone()))
        .collect();
    extract_inline_rust_fns(&user_mods)
}

/// Extract all top-level inline `rust function` declarations from `(module_name, file_display, src)` triples.
pub fn extract_inline_rust_fns(modules: &[(String, String, String)]) -> Vec<InlineRustFn> {
    let mut out = Vec::new();
    for (fid, (mod_name, file_display, src)) in modules.iter().enumerate() {
        let parsed = parse_oxs(src, FileId(fid as u32));
        for item in &parsed.module.items {
            let ItemKind::Fn(f) = &item.kind else {
                continue;
            };
            if !f.mods.is_rust {
                continue;
            }
            let Some(rb) = &f.rust_body else {
                continue;
            };
            let Some(ret) = oxs_ret_to_boundary(f.ret.as_ref()) else {
                continue;
            };
            let mut params = Vec::with_capacity(f.params.len());
            let mut ok = true;
            for p in &f.params {
                let Some(pty) = p.ty.as_ref().and_then(oxs_type_to_boundary_val) else {
                    ok = false;
                    break;
                };
                let pass = match pty {
                    BoundaryVal::Str => ParamPass::RefStr,
                    BoundaryVal::Bytes => ParamPass::RefBytes,
                    _ => ParamPass::Scalar,
                };
                params.push(LocalParamSpec {
                    name: p.name.name.clone(),
                    ty: pty,
                    pass,
                });
            }
            if !ok {
                continue;
            }
            let sym = user_bridge_symbol(mod_name, &f.name.name);
            out.push(InlineRustFn {
                file_display: file_display.clone(),
                fn_name: f.name.name.clone(),
                fn_span: item.span,
                body_span: rb.span,
                body_code: rb.code.clone(),
                params,
                ret,
                bridge_symbol: sym,
            });
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Cargo.lock assembly from embedded `rust-bridge.lock` + local crates
// ---------------------------------------------------------------------------

const RUST_BRIDGE_LOCK: &str = include_str!("../rust-bridge.lock");

fn fnv1a_64_bytes(parts: &[&[u8]]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for &b in *part {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn crate_rust_ident(pkg_name: &str) -> String {
    pkg_name.replace('-', "_")
}

#[derive(Clone)]
struct LockPkg {
    name: String,
    version: String,
    source: Option<String>,
    checksum: Option<String>,
    dependencies: Vec<String>,
}

fn parse_lock_packages(lock_text: &str) -> Result<Vec<LockPkg>, String> {
    let tbl: toml::Table = lock_text
        .parse()
        .map_err(|e| format!("cannot parse Cargo.lock: {e}"))?;
    let mut out = Vec::new();
    let Some(pkgs) = tbl.get("package").and_then(toml::Value::as_array) else {
        return Ok(out);
    };
    for p in pkgs {
        let Some(t) = p.as_table() else { continue };
        let name = t.get("name").and_then(toml::Value::as_str).unwrap_or("").to_string();
        let version = t.get("version").and_then(toml::Value::as_str).unwrap_or("").to_string();
        if name.is_empty() || version.is_empty() {
            continue;
        }
        let source = t.get("source").and_then(toml::Value::as_str).map(str::to_string);
        let checksum = t.get("checksum").and_then(toml::Value::as_str).map(str::to_string);
        let deps = t
            .get("dependencies")
            .and_then(toml::Value::as_array)
            .map_or_default(|arr| {
                arr.iter()
                    .filter_map(toml::Value::as_str)
                    .map(str::to_string)
                    .collect()
            });
        out.push(LockPkg {
            name,
            version,
            source,
            checksum,
            dependencies: deps,
        });
    }
    Ok(out)
}

fn qualify_unqualified_deps(deps: &mut [String], versions_by_name: &HashMap<String, Vec<String>>) {
    for d in deps {
        if !d.contains(' ') {
            if let Some(vs) = versions_by_name.get(d.as_str()) {
                if vs.len() == 1 {
                    *d = format!("{d} {}", vs[0]);
                }
            }
        }
    }
}

fn build_combined_cargo_lock(
    local_crates: &[LocalCrateSpec],
    bundled_features: &[String],
    has_inline: bool,
) -> Result<String, String> {
    let bridge_pkgs = parse_lock_packages(RUST_BRIDGE_LOCK)?;
    let mut bridge_versions_by_name: HashMap<String, Vec<String>> = HashMap::new();
    for p in &bridge_pkgs {
        bridge_versions_by_name
            .entry(p.name.clone())
            .or_default()
            .push(p.version.clone());
    }

    let mut registry_pkgs: BTreeMap<(String, String), LockPkg> = BTreeMap::new();
    let mut vendor_pkgs: Vec<LockPkg> = Vec::new();
    let mut inline_template_deps: Vec<String> = Vec::new();

    for mut p in bridge_pkgs {
        qualify_unqualified_deps(&mut p.dependencies, &bridge_versions_by_name);
        if p.source.is_some() {
            registry_pkgs.insert((p.name.clone(), p.version.clone()), p);
        } else if p.name == "oxiscript-inline-rust" {
            inline_template_deps = p.dependencies;
        } else if p.name != "oxiscript-user-bridge" {
            vendor_pkgs.push(p);
        }
    }

    let mut local_pkg_entries = Vec::new();
    for lc in local_crates {
        let lp = parse_lock_packages(&lc.cargo_lock)?;
        let mut local_versions_by_name: HashMap<String, Vec<String>> = HashMap::new();
        for p in &lp {
            local_versions_by_name
                .entry(p.name.clone())
                .or_default()
                .push(p.version.clone());
        }
        for mut p in lp {
            qualify_unqualified_deps(&mut p.dependencies, &local_versions_by_name);
            if p.source.is_some() {
                // Keep Cargo-resolved bridge entries immutable so a local crate enabling an
                // incompatible feature/version on a shared crate is caught by `--locked` cleanly.
                registry_pkgs
                    .entry((p.name.clone(), p.version.clone()))
                    .or_insert(p);
            } else if p.name == lc.pkg_name {
                local_pkg_entries.push(p);
            } else {
                return Err(format!(
                    "local crate `{}` depends on local path package `{}`; inline all helper crates inside `crates/` or keep external dependencies registry-locked",
                    lc.spec, p.name
                ));
            }
        }
    }

    let mut all_pkgs: Vec<LockPkg> = registry_pkgs.into_values().collect();
    all_pkgs.extend(vendor_pkgs);
    all_pkgs.extend(local_pkg_entries);

    if has_inline {
        let mut wanted_inline_names: BTreeSet<&str> = BTreeSet::new();
        for b in bundled_features {
            if let Some(def) = find_bundled(b) {
                for &pkg_name in def.lock_pkg_names {
                    wanted_inline_names.insert(pkg_name);
                }
            }
        }
        let mut inline_deps: Vec<String> = inline_template_deps
            .iter()
            .filter(|d| {
                let name = d.split_once(' ').map_or(d.as_str(), |(n, _)| n);
                wanted_inline_names.contains(name)
            })
            .cloned()
            .collect();
        for lc in local_crates {
            inline_deps.push(format!("{} {}", lc.pkg_name, lc.audit.pkg_version));
        }
        inline_deps.sort();
        inline_deps.dedup();
        all_pkgs.push(LockPkg {
            name: "oxiscript-inline-rust".to_string(),
            version: "0.0.1".to_string(),
            source: None,
            checksum: None,
            dependencies: inline_deps,
        });
    }

    let mut bridge_deps: Vec<String> = local_crates
        .iter()
        .map(|lc| format!("{} {}", lc.pkg_name, lc.audit.pkg_version))
        .collect();
    bridge_deps.push("oxiscript-rc".to_string());
    bridge_deps.push("oxiscript-rtbridge".to_string());
    if has_inline {
        bridge_deps.push("oxiscript-inline-rust".to_string());
    }
    bridge_deps.sort();
    bridge_deps.dedup();
    all_pkgs.push(LockPkg {
        name: "oxiscript-user-bridge".to_string(),
        version: "0.0.1".to_string(),
        source: None,
        checksum: None,
        dependencies: bridge_deps,
    });

    // Count versions per package name; strip `"name ver"` to `"name"` when unambiguous.
    let mut version_count: HashMap<String, usize> = HashMap::new();
    for p in &all_pkgs {
        *version_count.entry(p.name.clone()).or_insert(0) += 1;
    }

    all_pkgs.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));

    let mut out = String::from("# Generated deterministic Cargo.lock for 8.N user Rust bridge\nversion = 4\n");
    for mut p in all_pkgs {
        out.push_str("\n[[package]]\n");
        let _ = writeln!(out, "name = {:?}", p.name);
        let _ = writeln!(out, "version = {:?}", p.version);
        if let Some(src) = &p.source {
            let _ = writeln!(out, "source = {src:?}");
        }
        if let Some(ck) = &p.checksum {
            let _ = writeln!(out, "checksum = {ck:?}");
        }
        for d in &mut p.dependencies {
            if let Some((dn, _)) = d.split_once(' ') {
                if version_count.get(dn).copied().unwrap_or(0) <= 1 {
                    *d = dn.to_string();
                }
            }
        }
        p.dependencies.sort();
        p.dependencies.dedup();
        if !p.dependencies.is_empty() {
            out.push_str("dependencies = [\n");
            for d in &p.dependencies {
                let _ = writeln!(out, " {d:?},");
            }
            out.push_str("]\n");
        }
    }
    Ok(out)
}

fn emit_bridge_fn_wrapper(
    out: &mut String,
    sym: &str,
    rust_call_path: &str,
    params: &[LocalParamSpec],
    ret: &BoundaryRet,
) {
    let mut c_params = Vec::new();
    let mut conversions = Vec::new();
    let mut call_args = Vec::new();
    for (i, p) in params.iter().enumerate() {
        let an = format!("a{i}");
        match p.pass {
            ParamPass::Scalar => {
                let (c_ty, conv) = match p.ty {
                    BoundaryVal::Bool => ("i32", format!("{an} != 0")),
                    BoundaryVal::I8 => ("i32", format!("{an} as i8")),
                    BoundaryVal::I16 => ("i32", format!("{an} as i16")),
                    BoundaryVal::I32 => ("i32", an.clone()),
                    BoundaryVal::I64 => ("i64", an.clone()),
                    BoundaryVal::U8 => ("i32", format!("{an} as u8")),
                    BoundaryVal::U16 => ("i32", format!("{an} as u16")),
                    BoundaryVal::U32 => ("i32", format!("{an} as u32")),
                    BoundaryVal::U64 => ("i64", format!("{an} as u64")),
                    BoundaryVal::F32 => ("f32", an.clone()),
                    BoundaryVal::F64 => ("f64", an.clone()),
                    BoundaryVal::Str | BoundaryVal::Bytes => unreachable!(),
                };
                c_params.push(format!("{an}: {c_ty}"));
                call_args.push(conv);
            }
            ParamPass::RefStr | ParamPass::OwnedStr => {
                c_params.push(format!("{an}_ptr: u32, {an}_len: u32"));
                conversions.push(format!(
                    "let s{i}: &str = unsafe {{ oxiscript_rtbridge::glue::text({an}_ptr, {an}_len) }};"
                ));
                if p.pass == ParamPass::OwnedStr {
                    call_args.push(format!("s{i}.to_string()"));
                } else {
                    call_args.push(format!("s{i}"));
                }
            }
            ParamPass::RefBytes | ParamPass::OwnedBytes => {
                c_params.push(format!("{an}_ptr: u32, {an}_len: u32"));
                conversions.push(format!(
                    "let b{i}: &[u8] = unsafe {{ oxiscript_rtbridge::glue::bytes({an}_ptr, {an}_len) }};"
                ));
                if p.pass == ParamPass::OwnedBytes {
                    call_args.push(format!("b{i}.to_vec()"));
                } else {
                    call_args.push(format!("b{i}"));
                }
            }
        }
    }

    let c_ret = match ret {
        BoundaryRet::Void => "",
        BoundaryRet::Val(BoundaryVal::Str | BoundaryVal::Bytes) | BoundaryRet::Result(_) => " -> i32",
        BoundaryRet::Val(
            BoundaryVal::Bool
            | BoundaryVal::I8
            | BoundaryVal::I16
            | BoundaryVal::I32
            | BoundaryVal::U8
            | BoundaryVal::U16
            | BoundaryVal::U32,
        ) => " -> i32",
        BoundaryRet::Val(BoundaryVal::I64 | BoundaryVal::U64) => " -> i64",
        BoundaryRet::Val(BoundaryVal::F32) => " -> f32",
        BoundaryRet::Val(BoundaryVal::F64) => " -> f64",
    };

    let _ = writeln!(out, "#[no_mangle]");
    let _ = writeln!(
        out,
        "pub extern \"C\" fn {sym}({}){c_ret} {{",
        c_params.join(", ")
    );
    out.push_str("    ensure_panic_hook();\n");
    for c in &conversions {
        let _ = writeln!(out, "    {c}");
    }
    let call_expr = format!("{rust_call_path}({})", call_args.join(", "));
    match ret {
        BoundaryRet::Void => {
            let _ = writeln!(out, "    {call_expr};");
        }
        BoundaryRet::Val(BoundaryVal::Str) => {
            let _ = writeln!(out, "    oxiscript_rtbridge::glue::ret_string(Ok({call_expr}))");
        }
        BoundaryRet::Val(BoundaryVal::Bytes) => {
            let _ = writeln!(out, "    oxiscript_rtbridge::glue::ret_bytes(Ok({call_expr}))");
        }
        BoundaryRet::Val(BoundaryVal::Bool) => {
            let _ = writeln!(out, "    i32::from({call_expr})");
        }
        BoundaryRet::Val(BoundaryVal::I8 | BoundaryVal::I16 | BoundaryVal::U8 | BoundaryVal::U16 | BoundaryVal::U32) => {
            let _ = writeln!(out, "    ({call_expr}) as i32");
        }
        BoundaryRet::Val(BoundaryVal::U64) => {
            let _ = writeln!(out, "    ({call_expr}) as i64");
        }
        BoundaryRet::Val(_) => {
            let _ = writeln!(out, "    {call_expr}");
        }
        BoundaryRet::Result(None) => {
            let _ = writeln!(out, "    oxiscript_rtbridge::glue::ret_unit_res({call_expr})");
        }
        BoundaryRet::Result(Some(BoundaryVal::Str)) => {
            let _ = writeln!(out, "    oxiscript_rtbridge::glue::ret_string({call_expr})");
        }
        BoundaryRet::Result(Some(BoundaryVal::Bytes)) => {
            let _ = writeln!(out, "    oxiscript_rtbridge::glue::ret_bytes({call_expr})");
        }
        BoundaryRet::Result(Some(BoundaryVal::Bool)) => {
            let _ = writeln!(out, "    oxiscript_rtbridge::glue::ret_bool_res({call_expr})");
        }
        BoundaryRet::Result(Some(BoundaryVal::I32)) => {
            let _ = writeln!(out, "    oxiscript_rtbridge::glue::ret_i32_res({call_expr})");
        }
        BoundaryRet::Result(Some(
            BoundaryVal::I8 | BoundaryVal::I16 | BoundaryVal::U8 | BoundaryVal::U16 | BoundaryVal::U32,
        )) => {
            let _ = writeln!(
                out,
                "    oxiscript_rtbridge::glue::ret_i32_res(({call_expr}).map(|v| v as i32))"
            );
        }
        BoundaryRet::Result(Some(BoundaryVal::I64)) => {
            let _ = writeln!(out, "    oxiscript_rtbridge::glue::ret_i64_res({call_expr})");
        }
        BoundaryRet::Result(Some(BoundaryVal::U64)) => {
            let _ = writeln!(
                out,
                "    oxiscript_rtbridge::glue::ret_i64_res(({call_expr}).map(|v| v as i64))"
            );
        }
        BoundaryRet::Result(Some(BoundaryVal::F32)) => {
            let _ = writeln!(out, "    oxiscript_rtbridge::glue::ret_f32_res({call_expr})");
        }
        BoundaryRet::Result(Some(BoundaryVal::F64)) => {
            let _ = writeln!(out, "    oxiscript_rtbridge::glue::ret_f64_res({call_expr})");
        }
    }
    out.push_str("}\n\n");
}

fn boundary_fn_ir_sig(params: &[LocalParamSpec], ret: &BoundaryRet) -> IrSig {
    let ps = params.iter().map(|p| p.ty.ir_ty()).collect();
    let rets = match ret {
        BoundaryRet::Void => Vec::new(),
        BoundaryRet::Val(BoundaryVal::Str | BoundaryVal::Bytes) | BoundaryRet::Result(_) => {
            vec![IrTy::I32]
        }
        BoundaryRet::Val(bv) => vec![bv.ir_ty()],
    };
    IrSig { params: ps, rets }
}

fn rust_ret_type_src(ret: &BoundaryRet) -> String {
    match ret {
        BoundaryRet::Void => "()".to_string(),
        BoundaryRet::Val(bv) => bv.rust_owned_ty().to_string(),
        BoundaryRet::Result(None) => "Result<(), String>".to_string(),
        BoundaryRet::Result(Some(bv)) => format!("Result<{}, String>", bv.rust_owned_ty()),
    }
}

fn generate_inline_crate_src(
    inline_fns: &[InlineRustFn],
) -> (String, Vec<InlineMapEntry>) {
    let mut src = String::from("#![forbid(unsafe_code)]\n#![allow(unused_variables, dead_code, unused_imports)]\n\n");
    let mut map = Vec::with_capacity(inline_fns.len());
    for f in inline_fns {
        let rs_fn_start = src.len();
        let params: Vec<String> = f
            .params
            .iter()
            .map(|p| {
                let rty = match p.pass {
                    ParamPass::RefStr => "&str",
                    ParamPass::RefBytes => "&[u8]",
                    _ => p.ty.rust_owned_ty(),
                };
                format!("{}: {rty}", p.name)
            })
            .collect();
        let ret_ty = rust_ret_type_src(&f.ret);
        let _ = write!(
            src,
            "pub fn {}({}) -> {ret_ty} {{",
            f.bridge_symbol,
            params.join(", ")
        );
        let rs_body_start = src.len();
        src.push_str(&f.body_code);
        let rs_body_end = src.len();
        src.push_str("}\n\n");
        let rs_fn_end = src.len();
        map.push(InlineMapEntry {
            fn_name: f.fn_name.clone(),
            file_display: f.file_display.clone(),
            fn_span: f.fn_span,
            rs_fn_start,
            rs_fn_end,
            rs_body_start,
            rs_body_end,
            oxs_body_content_lo: f.body_span.lo + 1,
        });
    }
    (src, map)
}

/// The effective user id, without a libc dependency: the owner of a file this process creates.
#[cfg(unix)]
fn current_uid(base: &Path) -> Result<u32, String> {
    use std::os::unix::fs::MetadataExt;
    if let Ok(md) = fs::metadata("/proc/self") {
        return Ok(md.uid());
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let probe = base.join(format!(".oxi-uid-probe-{}-{nanos}", std::process::id()));
    let f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .map_err(|e| format!("cannot determine the user id for the Rust build cache: {e}"))?;
    let uid = f.metadata().map(|m| m.uid());
    drop(f);
    let _ = fs::remove_file(&probe);
    uid.map_err(|e| format!("cannot determine the user id for the Rust build cache: {e}"))
}

/// The Rust build cache root (BA-8N3-02): a directory private to this user under the temporary
/// directory (`TMPDIR`). A fixed shared name (`/tmp/oxi-rust-cache`) let another local user create it
/// first and then plant symlinks (the generated files are written through them) or replace cached
/// build-script binaries in the shared target directory, which cargo runs natively as the builder.
/// The directory is created with mode 0700; an existing one must be a real directory owned by this
/// user with no group or other permissions, or the build is refused.
pub(crate) fn rust_cache_root() -> Result<PathBuf, String> {
    let base = std::env::temp_dir();
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
        let uid = current_uid(&base)?;
        let root = base.join(format!("oxi-rust-cache-{uid}"));
        match fs::DirBuilder::new().mode(0o700).create(&root) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => {
                return Err(format!("cannot create the Rust build cache `{}`: {e}", root.display()));
            }
        }
        let md = fs::symlink_metadata(&root)
            .map_err(|e| format!("cannot inspect the Rust build cache `{}`: {e}", root.display()))?;
        if !md.file_type().is_dir() || md.uid() != uid || md.permissions().mode() & 0o077 != 0 {
            return Err(format!(
                "the Rust build cache `{}` is not a private directory of this user (it must be a real directory owned by uid {uid} with mode 0700); remove it, or set TMPDIR to a private directory",
                root.display()
            ));
        }
        Ok(root)
    }
    #[cfg(not(unix))]
    {
        let root = base.join("oxi-rust-cache");
        fs::create_dir_all(&root)
            .map_err(|e| format!("cannot create the Rust build cache `{}`: {e}", root.display()))?;
        Ok(root)
    }
}

pub type CustomBuildResult =
    Result<(Option<CustomRuntime>, HashMap<String, String>), (Vec<Diag>, HashMap<String, String>)>;

/// Either run `cargo check` (for `oxi check`) or `cargo build --release` (for `oxi run`/`oxi build`)
/// over all opted-in local crates and inline `rust function`s, returning mapped `OXS-E0414`
/// diagnostics on failure or `Some(CustomRuntime)` when building.
pub fn check_or_build(
    canon_root: &Path,
    local_crates: &[LocalCrateSpec],
    inline_fns: &[InlineRustFn],
    bundled_features: &[String],
    oxs_sources: &HashMap<String, crate::project::SourceFile>,
    build_wasm: bool,
) -> CustomBuildResult {
    if local_crates.is_empty() && inline_fns.is_empty() {
        return Ok((None, HashMap::new()));
    }

    let mut extra_sources = HashMap::new();
    for lc in local_crates {
        for (rel, content) in &lc.rs_sources {
            let display = lc
                .dir
                .join(rel)
                .strip_prefix(canon_root)
                .map_or_else(|_| format!("{}/{rel}", lc.spec), SlashPath::slash);
            extra_sources.insert(display, content.clone());
        }
    }

    let has_inline = !inline_fns.is_empty();
    let bundled_key = bundled_features.join(",");
    let mut hash_inputs: Vec<&[u8]> = vec![bundled_key.as_bytes(), RUST_BRIDGE_LOCK.as_bytes()];
    for lc in local_crates {
        hash_inputs.push(lc.spec.as_bytes());
        hash_inputs.push(lc.cargo_toml.as_bytes());
        hash_inputs.push(lc.cargo_lock.as_bytes());
        for (p, s) in &lc.rs_sources {
            hash_inputs.push(p.as_bytes());
            hash_inputs.push(s.as_bytes());
        }
    }
    for f in inline_fns {
        hash_inputs.push(f.bridge_symbol.as_bytes());
        hash_inputs.push(f.body_code.as_bytes());
    }
    let build_key = fnv1a_64_bytes(&hash_inputs);

    let wrap_err = |msg: String| {
        let fallback_file = inline_fns
            .first()
            .map_or_else(|| "main.oxs".to_string(), |f| f.file_display.clone());
        (vec![simple_diag(&fallback_file, msg)], extra_sources.clone())
    };

    if let Some(d) = refuse_host_reads_in_inline(inline_fns, oxs_sources) {
        return Err((d, extra_sources));
    }

    let cache_root = rust_cache_root().map_err(wrap_err)?;
    let ws_dir = cache_root.join(format!("ws_{build_key}"));
    let target_dir = cache_root.join("target");
    // BA-8N3-03: every build shares `target_dir`, and the bridge lands at one fixed path in it. Hold an
    // exclusive lock from writing the workspace until the built module is read, so a concurrent build
    // (another `oxi` or a parallel test) cannot overwrite it in between and hand this program its bridge.
    let lock_path = cache_root.join("build.lock");
    let build_lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
        .map_err(|e| wrap_err(format!("cannot open `{}`: {e}", lock_path.display())))?;
    build_lock
        .lock()
        .map_err(|e| wrap_err(format!("cannot lock `{}`: {e}", lock_path.display())))?;

    materialize_vendor(&ws_dir.join("vendor")).map_err(wrap_err)?;

    let local_dep_paths: Vec<(String, String)> = local_crates
        .iter()
        .map(|lc| (lc.pkg_name.clone(), lc.dir.slash()))
        .collect();
    let local_deps: Vec<(&str, &str)> = local_dep_paths
        .iter()
        .map(|(n, p)| (n.as_str(), p.as_str()))
        .collect();

    let (_inline_src, inline_map) = if has_inline {
        let (src, map) = generate_inline_crate_src(inline_fns);
        let inline_cargo = inline_cargo_toml(bundled_features, &local_deps);
        write_if_changed(&ws_dir.join("inline/Cargo.toml"), &inline_cargo).map_err(wrap_err)?;
        write_if_changed(&ws_dir.join("inline/src/lib.rs"), &src).map_err(wrap_err)?;
        (Some(src), map)
    } else {
        (None, Vec::new())
    };

    // Bridge cdylib crate (`oxiscript-user-bridge`)
    let bridge_cargo = bridge_cargo_toml(bundled_features, has_inline, &local_deps);
    write_if_changed(&ws_dir.join("bridge/Cargo.toml"), &bridge_cargo).map_err(wrap_err)?;
    write_if_changed(
        &ws_dir.join("bridge/build.rs"),
        "fn main() {\n    if std::env::var(\"CARGO_CFG_TARGET_ARCH\").as_deref() == Ok(\"wasm32\") {\n        println!(\"cargo:rustc-link-arg-cdylib=-zstack-size=131072\");\n        println!(\"cargo:rustc-link-arg-cdylib=--export=__heap_base\");\n    }\n}\n",
    )
    .map_err(wrap_err)?;

    let mut bridge_lib = String::from(
        "#![allow(unused_extern_crates, unused_imports, clippy::all, clippy::pedantic)]\nextern crate oxiscript_rc;\nextern crate oxiscript_rtbridge;\n\n#[inline(always)]\nfn ensure_panic_hook() {\n    #[cfg(target_arch = \"wasm32\")]\n    {\n        static HOOK: std::sync::Once = std::sync::Once::new();\n        HOOK.call_once(oxiscript_rtbridge::glue::install_panic_hook);\n    }\n}\n\n",
    );
    let mut exports = Vec::new();
    for lc in local_crates {
        let rust_krate = crate_rust_ident(&lc.pkg_name);
        for f in &lc.fns {
            let call_path = format!("{rust_krate}::{}", f.rust_name);
            emit_bridge_fn_wrapper(&mut bridge_lib, &f.bridge_symbol, &call_path, &f.params, &f.ret);
            exports.push((
                f.bridge_symbol.clone(),
                boundary_fn_ir_sig(&f.params, &f.ret),
                lc.spec.clone(),
            ));
        }
    }
    for f in inline_fns {
        let call_path = format!("oxiscript_inline_rust::{}", f.bridge_symbol);
        emit_bridge_fn_wrapper(&mut bridge_lib, &f.bridge_symbol, &call_path, &f.params, &f.ret);
        exports.push((
            f.bridge_symbol.clone(),
            boundary_fn_ir_sig(&f.params, &f.ret),
            "inline".to_string(),
        ));
    }
    write_if_changed(&ws_dir.join("bridge/src/lib.rs"), &bridge_lib).map_err(wrap_err)?;

    let root_toml = workspace_cargo_toml(has_inline);
    write_if_changed(&ws_dir.join("Cargo.toml"), &root_toml).map_err(wrap_err)?;

    let combined_lock =
        build_combined_cargo_lock(local_crates, bundled_features, has_inline).map_err(wrap_err)?;
    write_if_changed(&ws_dir.join("Cargo.lock"), &combined_lock).map_err(wrap_err)?;

    let mut encoded_flags = build_encoded_rustflags(&ws_dir, canon_root);
    let _ = &mut encoded_flags;

    let mut cmd = Command::new("cargo");
    if build_wasm {
        cmd.args([
            "build",
            "--release",
            "-p",
            "oxiscript-user-bridge",
            "--target",
            "wasm32-unknown-unknown",
            "--locked",
            "--offline",
            "--message-format=json",
        ]);
    } else {
        cmd.args([
            "check",
            "-p",
            "oxiscript-user-bridge",
            "--target",
            "wasm32-unknown-unknown",
            "--locked",
            "--offline",
            "--message-format=json",
        ]);
    }
    for var in [
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
        "CLIPPY_ARGS",
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
    ] {
        cmd.env_remove(var);
    }
    cmd.env("CARGO_ENCODED_RUSTFLAGS", &encoded_flags)
        .env("CARGO_NET_OFFLINE", "true")
        .env("CARGO_INCREMENTAL", "0");
    if build_wasm {
        cmd.env("CARGO_PROFILE_RELEASE_PANIC", "abort")
            .env("CARGO_PROFILE_RELEASE_OPT_LEVEL", "s")
            .env("CARGO_PROFILE_RELEASE_STRIP", "symbols");
    }
    let out = cmd
        .current_dir(cargo_cwd())
        .arg("--manifest-path")
        .arg(ws_dir.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target_dir)
        .output()
        .map_err(|e| wrap_err(format!("failed to invoke `cargo`: {e}")))?;

    if !out.status.success() {
        let diags = parse_cargo_error_output(
            &out.stdout,
            &out.stderr,
            &ws_dir,
            canon_root,
            local_crates,
            &inline_map,
            oxs_sources,
        );
        return Err(if diags.is_empty() {
            wrap_err("Rust compilation failed".to_string())
        } else {
            (diags, extra_sources)
        });
    }

    if !inline_fns.is_empty() {
        if let Some(why) = inline_dep_info_violation(&out.stdout, &ws_dir) {
            return Err(wrap_err(why));
        }
    }

    if build_wasm {
        let wasm_path = target_dir.join("wasm32-unknown-unknown/release/oxiscript_user_bridge.wasm");
        let mut wasm = fs::read(&wasm_path)
            .map_err(|e| wrap_err(format!("cannot read compiled bridge `{}`: {e}", wasm_path.display())))?;
        drop(build_lock);
        // BA-8N3-07: the module may export only what the toolchain expects of it
        if let Err(why) = check_export_whitelist(&wasm, &exports, bundled_features) {
            let mut refusal = wrap_err(why);
            for d in &mut refusal.0 {
                d.code = "OXS-E0437".to_string();
            }
            return Err(refusal);
        }
        scrub_precompiled_rustc_paths(&mut wasm);
        Ok((Some(CustomRuntime { wasm, exports }), extra_sources))
    } else {
        Ok((None, extra_sources))
    }
}

fn leb_u32(b: &[u8], pos: &mut usize) -> Option<u32> {
    let mut r: u64 = 0;
    for shift in (0..35).step_by(7) {
        let byte = *b.get(*pos)?;
        *pos += 1;
        r |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return u32::try_from(r).ok();
        }
    }
    None
}

/// The names in the export section of a Wasm module (no validation: the linker validates the module later).
pub(crate) fn wasm_export_names(wasm: &[u8]) -> Result<Vec<String>, String> {
    const BAD: &str = "the compiled Rust runtime is not a well-formed Wasm module";
    if wasm.len() < 8 || &wasm[..4] != b"\0asm" {
        return Err(BAD.to_string());
    }
    let mut pos = 8;
    while pos < wasm.len() {
        let id = wasm[pos];
        pos += 1;
        let size = leb_u32(wasm, &mut pos).ok_or(BAD)? as usize;
        let end = pos.checked_add(size).filter(|e| *e <= wasm.len()).ok_or(BAD)?;
        if id == 7 {
            let mut p = pos;
            let n = leb_u32(wasm, &mut p).ok_or(BAD)?;
            let mut names = Vec::new();
            for _ in 0..n {
                let len = leb_u32(wasm, &mut p).ok_or(BAD)? as usize;
                let name_end = p.checked_add(len).filter(|e| *e <= end).ok_or(BAD)?;
                names.push(String::from_utf8_lossy(&wasm[p..name_end]).to_string());
                p = name_end;
                p = p.checked_add(1).ok_or(BAD)?;
                leb_u32(wasm, &mut p).ok_or(BAD)?;
            }
            return Ok(names);
        }
        pos = end;
    }
    Ok(Vec::new())
}

/// Exports every compiled bridge runtime carries besides the ABI table (`oxiscript_abi::exports`) and the `oxb_*`
/// bridge: the linker's own symbols (`memory`, `__heap_base`, `__data_end`, `__indirect_function_table`), the float
/// and scheduler helpers the code generator imports (`oxi_str_from_f32`, `oxi_sched_deinit`), and the runtime-internal
/// names the linker renames or patches (`oxi_gc_*` become the ABI `oxi_collect_*`, `oxi_rt_floor` is patched at link
/// time, `oxi_rt_scratch_cap` backs `oxi_scratch_cap`; see `oxiscript-wasm/src/link.rs`). Found by building every
/// bundled crate (`ba_8n3_11`) and a clean local crate; a new runtime export lands here on purpose.
const LINKER_AND_RUNTIME_EXPORTS: &[&str] = &[
    "memory",
    "__heap_base",
    "__data_end",
    "__indirect_function_table",
    "oxi_str_from_f32",
    "oxi_sched_deinit",
    "oxi_gc_config",
    "oxi_gc_stat",
    "oxi_gc_step",
    "oxi_rt_floor",
    "oxi_rt_scratch_cap",
    "oxi_ensure_panic_hook",
];

/// Names the custom runtime may export: ABI functions and globals of the runtime, the scheduler and float helpers
/// the code generator imports, the `oxb_*` of the opted-in bundled crates and `oxb_take_*`, exactly the `oxb_u_*` of
/// this build, and the linker's own `memory`, `__heap_base`, `__data_end`, `__indirect_function_table`.
fn export_is_expected(name: &str, user_exports: &[(String, IrSig, String)], bundled: &[String]) -> bool {
    use oxiscript_abi::exports::{Provider, EXPORTS};
    if LINKER_AND_RUNTIME_EXPORTS.contains(&name) {
        return true;
    }
    if oxiscript_ir::rt::is_sched_import(name) {
        return true;
    }
    if EXPORTS.iter().any(|e| e.name == name && e.provider == Provider::Runtime) {
        return true;
    }
    if name.starts_with("oxb_u_") {
        return user_exports.iter().any(|(sym, _, _)| sym == name);
    }
    if oxiscript_ir::rt::user_bridge_take_sig(name).is_some() {
        return true;
    }
    if let Some(krates) = oxiscript_ir::rt::bridge_crates(name) {
        return krates.is_empty() || krates.iter().any(|k| bundled.iter().any(|b| b == k));
    }
    false
}

/// BA-8N3-07: refuse a compiled custom runtime that exports anything else (a raw `#[no_mangle]` from a dependency
/// or a macro, a symbol shadowing an `oxb_*` of another crate). The linker re-exports only ABI functions anyway;
/// this is the check that stops a crate from shipping a symbol the build did not expect.
fn check_export_whitelist(wasm: &[u8], user_exports: &[(String, IrSig, String)], bundled: &[String]) -> Result<(), String> {
    let names = wasm_export_names(wasm)?;
    let mut bad: Vec<&String> = names.iter().filter(|n| !export_is_expected(n, user_exports, bundled)).collect();
    bad.sort();
    if bad.is_empty() {
        return Ok(());
    }
    let shown: Vec<String> = bad.iter().take(5).map(|n| n.escape_default().to_string()).collect();
    Err(format!(
        "the compiled Rust runtime exports {} symbol(s) the build did not expect ({}{}); a linked crate (or a macro it uses) carries `#[no_mangle]` / `#[export_name]` or shadows a runtime export, and the build is refused (OXS-E0437)",
        bad.len(),
        shown.join(", "),
        if bad.len() > shown.len() { ", ..." } else { "" }
    ))
}

fn rustc_info() -> (Option<String>, Option<String>) {
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string());
    let commit = Command::new(&rustc)
        .arg("-vV")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("commit-hash: ").map(|h| h.trim().to_string()))
        });
    let sysroot = Command::new(&rustc)
        .args(["--print", "sysroot"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    (commit, sysroot)
}

fn build_encoded_rustflags(ws_dir: &Path, canon_root: &Path) -> String {
    let mut flags: Vec<String> = vec![
        "-C".into(),
        "target-feature=-nontrapping-fptoint,-reference-types,-simd128,-tail-call,+bulk-memory,+sign-ext,+multivalue".into(),
        "-C".into(),
        "panic=abort".into(),
    ];
    let mut add_remap = |from: &str, to: &str| {
        if !from.is_empty() {
            flags.push("--remap-path-prefix".into());
            flags.push(format!("{from}={to}"));
        }
    };
    if let Ok(h) = std::env::var("HOME") {
        add_remap(&h, "/h");
    }
    if let Ok(ch) = std::env::var("CARGO_HOME") {
        add_remap(&ch, "/cargo");
    } else if let Ok(h) = std::env::var("HOME") {
        add_remap(&format!("{h}/.cargo"), "/cargo");
    }
    add_remap(&ws_dir.to_string_lossy(), "/oxi-bridge");
    add_remap(&canon_root.to_string_lossy(), "/oxi-project");
    let (commit, sysroot) = rustc_info();
    if let Some(sr) = sysroot {
        add_remap(&sr, "/rust");
    }
    if let Some(hash) = commit {
        add_remap(&format!("/rustc/{hash}"), "/rust");
    }
    flags.join("\x1f")
}

fn scrub_precompiled_rustc_paths(wasm: &mut [u8]) {
    const PREFIX: &[u8] = b"/rustc/";
    const REPL: &[u8] = b"/rust/core/____________________________________/";
    let mut i = 0;
    while i + REPL.len() <= wasm.len() {
        if &wasm[i..i + PREFIX.len()] == PREFIX
            && wasm[i + PREFIX.len() + 40] == b'/'
            && wasm[i + PREFIX.len()..i + PREFIX.len() + 40]
                .iter()
                .all(u8::is_ascii_hexdigit)
        {
            wasm[i..i + REPL.len()].copy_from_slice(REPL);
            i += REPL.len();
        } else {
            i += 1;
        }
    }
}

fn simple_diag(file: &str, message: String) -> Diag {
    diag_with_code(file, "OXS-E0414", "error", message)
}

fn diag_with_code(file: &str, code: &str, severity: &'static str, message: String) -> Diag {
    let p = Pos {
        byte: 0,
        line: 1,
        col: 1,
        utf16: 1,
    };
    Diag {
        code: code.to_string(),
        severity,
        message,
        file: file.to_string(),
        range: Range { start: p.clone(), end: p },
        fixes: Vec::new(),
    }
}

fn parse_cargo_error_output(
    stdout: &[u8],
    stderr: &[u8],
    ws_dir: &Path,
    canon_root: &Path,
    local_crates: &[LocalCrateSpec],
    inline_map: &[InlineMapEntry],
    oxs_sources: &HashMap<String, crate::project::SourceFile>,
) -> Vec<Diag> {
    let mut diags = Vec::new();
    let inline_abs = fs::canonicalize(ws_dir.join("inline/src/lib.rs"))
        .unwrap_or_else(|_| ws_dir.join("inline/src/lib.rs"));

    for line in String::from_utf8_lossy(stdout).lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if v.get("reason").and_then(serde_json::Value::as_str) != Some("compiler-message") {
            continue;
        }
        let Some(msg_obj) = v.get("message") else {
            continue;
        };
        let level = msg_obj.get("level").and_then(serde_json::Value::as_str).unwrap_or("");
        if level != "error" && level != "error: internal compiler error" {
            continue;
        }
        let msg_text = msg_obj
            .get("message")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("rustc error");
        let rustc_code = msg_obj
            .pointer("/code/code")
            .and_then(serde_json::Value::as_str);
        let spans = msg_obj
            .get("spans")
            .and_then(serde_json::Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let primary = spans
            .iter()
            .find(|s| s.get("is_primary").and_then(serde_json::Value::as_bool) == Some(true))
            .or_else(|| spans.first());

        let mut text = if let Some(rc) = rustc_code {
            format!("[rustc {rc}] {msg_text}")
        } else {
            msg_text.to_string()
        };
        if let Some(lbl) = primary.and_then(|s| s.get("label")).and_then(serde_json::Value::as_str) {
            if !lbl.is_empty() && !text.contains(lbl) {
                let _ = write!(text, " ({lbl})");
            }
        }

        if let Some(sp) = primary {
            let fname = sp.get("file_name").and_then(serde_json::Value::as_str).unwrap_or("");
            let byte_start = sp.get("byte_start").and_then(serde_json::Value::as_u64).unwrap_or(0) as usize;
            let byte_end = sp.get("byte_end").and_then(serde_json::Value::as_u64).unwrap_or(byte_start as u64) as usize;

            let unmapped = if let Some(rest) = fname.strip_prefix("/oxi-project/") {
                canon_root.join(rest)
            } else if let Some(rest) = fname.strip_prefix("/oxi-bridge/") {
                ws_dir.join(rest)
            } else {
                let fpath = Path::new(fname);
                if fpath.is_absolute() {
                    fpath.to_path_buf()
                } else {
                    ws_dir.join(fpath)
                }
            };
            let resolved_f = fs::canonicalize(&unmapped).unwrap_or(unmapped);

            let is_inline_file = !inline_map.is_empty()
                && (resolved_f == inline_abs
                    || fname == "inline/src/lib.rs"
                    || fname.ends_with("/inline/src/lib.rs"));

            if is_inline_file {
                if let Some(mapped) = map_inline_span(
                    byte_start,
                    byte_end,
                    inline_map,
                    oxs_sources,
                    &text,
                ) {
                    diags.push(mapped);
                    continue;
                }
            }

            // Local crate .rs span
            let line_start = sp.get("line_start").and_then(serde_json::Value::as_u64).unwrap_or(1) as u32;
            let col_start = sp.get("column_start").and_then(serde_json::Value::as_u64).unwrap_or(1) as u32;
            let line_end = sp.get("line_end").and_then(serde_json::Value::as_u64).unwrap_or(u64::from(line_start)) as u32;
            let col_end = sp.get("column_end").and_then(serde_json::Value::as_u64).unwrap_or(u64::from(col_start)) as u32;

            let mut mapped_file: Option<String> = None;
            if resolved_f.starts_with(canon_root) {
                mapped_file = Some(resolved_f.strip_prefix(canon_root).unwrap_or(&resolved_f).slash());
            } else {
                for lc in local_crates {
                    if let Ok(rel) = resolved_f.strip_prefix(&lc.dir) {
                        mapped_file = Some(
                            lc.dir
                                .join(rel)
                                .strip_prefix(canon_root)
                                .map_or_else(|_| format!("{}/{}", lc.spec, rel.slash()), SlashPath::slash),
                        );
                        break;
                    }
                }
            }
            if let Some(mf) = mapped_file {
                diags.push(Diag {
                    code: "OXS-E0414".to_string(),
                    severity: "error",
                    message: text,
                    file: mf,
                    range: Range {
                        start: Pos {
                            byte: byte_start as u32,
                            line: line_start,
                            col: col_start,
                            utf16: col_start,
                        },
                        end: Pos {
                            byte: byte_end as u32,
                            line: line_end,
                            col: col_end,
                            utf16: col_end,
                        },
                    },
                    fixes: Vec::new(),
                });
                continue;
            }
            // BA-8N3-05: a primary span in a file that belongs to neither the inline block nor the project is
            // what a smuggled `#[path = "/etc/..."] mod m;` produces; its message would quote that file
            if !inline_map.is_empty() && !fname.is_empty() {
                text = "rustc reported an error in a file outside this program and its crates (the message is not shown, as it may quote that file); an inline `rust function` may only use its own code and opted-in crates".to_string();
            }
        }

        let fallback = inline_map
            .first()
            .map(|e| e.file_display.clone())
            .or_else(|| local_crates.first().map(|c| format!("{}/src/lib.rs", c.spec)))
            .unwrap_or_else(|| "main.oxs".to_string());
        diags.push(simple_diag(&fallback, text));
    }

    if diags.is_empty() {
        // the private cache path is no business of the diagnostics (JSON output, logs)
        let mut stderr_str = String::from_utf8_lossy(stderr).trim().to_string();
        for (from, to) in [
            (ws_dir.to_string_lossy().into_owned(), "<rust-build>".to_string()),
            (canon_root.to_string_lossy().into_owned(), ".".to_string()),
        ] {
            if !from.is_empty() {
                stderr_str = stderr_str.replace(&from, &to);
            }
        }
        if !stderr_str.is_empty() {
            let fallback = oxs_sources
                .keys()
                .find(|k| !k.starts_with("rust:"))
                .or_else(|| oxs_sources.keys().next())
                .cloned()
                .unwrap_or_else(|| "main.oxs".to_string());
            let msg = format_cargo_stderr_diagnostic(&stderr_str, local_crates);
            diags.push(simple_diag(&fallback, msg));
        }
    }
    diags
}

fn map_inline_span(
    byte_start: usize,
    byte_end: usize,
    inline_map: &[InlineMapEntry],
    oxs_sources: &HashMap<String, crate::project::SourceFile>,
    msg: &str,
) -> Option<Diag> {
    let entry = inline_map
        .iter()
        .find(|e| byte_start >= e.rs_fn_start && byte_start <= e.rs_fn_end)?;
    let (oxs_lo, oxs_hi) = if byte_start >= entry.rs_body_start && byte_start <= entry.rs_body_end {
        let lo = entry.oxs_body_content_lo + (byte_start - entry.rs_body_start) as u32;
        let clamped_end = byte_end.clamp(byte_start, entry.rs_body_end);
        let hi = entry.oxs_body_content_lo + (clamped_end - entry.rs_body_start) as u32;
        (lo, hi.max(lo))
    } else {
        (entry.fn_span.lo, entry.fn_span.hi)
    };

    let sf = oxs_sources.get(&entry.file_display);
    let pos_at = |b: u32| -> Pos {
        if let Some(f) = sf {
            let (line, col, utf16) = f.pos(b);
            Pos {
                byte: b,
                line,
                col,
                utf16,
            }
        } else {
            Pos {
                byte: b,
                line: 1,
                col: 1,
                utf16: 1,
            }
        }
    };
    Some(Diag {
        code: "OXS-E0414".to_string(),
        severity: "error",
        message: format!("in `rust function {}`: {msg}", entry.fn_name),
        file: entry.file_display.clone(),
        range: Range {
            start: pos_at(oxs_lo),
            end: pos_at(oxs_hi),
        },
        fixes: Vec::new(),
    })
}

/// Macros that read the building machine at compile time: a file (`include*!`) or an environment
/// variable (`env!`, `option_env!`).
const HOST_READ_MACROS: &[&str] = &["include", "include_str", "include_bytes", "option_env", "env"];

/// BA-8N3-05: an inline `rust function` is advertised as code that does nothing on the building
/// machine (`#![forbid(unsafe_code)]`, no build script, no proc-macro). `include_str!("/home/u/.ssh/id_rsa")`,
/// `env!("TOKEN")` and `#[path = "/abs/file.rs"] mod m;` would still read any file or variable the
/// builder can read and bake it into the module. Refuse them (also when the name is passed to a
/// `macro_rules!` helper, which is how `m!(include_str)` would hide the call).
fn refuse_host_reads_in_inline(
    inline_fns: &[InlineRustFn],
    oxs_sources: &HashMap<String, crate::project::SourceFile>,
) -> Option<Vec<Diag>> {
    use proc_macro2::{Delimiter, TokenStream, TokenTree};

    fn ident_name(i: &proc_macro2::Ident) -> String {
        let s = i.to_string();
        s.strip_prefix("r#").map_or(s.clone(), str::to_string)
    }
    fn is_colon(t: Option<&TokenTree>) -> bool {
        matches!(t, Some(TokenTree::Punct(p)) if p.as_char() == ':')
    }
    fn walk(ts: TokenStream, hits: &mut Vec<(proc_macro2::Span, String)>) {
        let toks: Vec<TokenTree> = ts.into_iter().collect();
        for (k, t) in toks.iter().enumerate() {
            match t {
                TokenTree::Ident(id) => {
                    let name = ident_name(id);
                    if !HOST_READ_MACROS.contains(&name.as_str()) {
                        continue;
                    }
                    let bang = matches!(toks.get(k + 1), Some(TokenTree::Punct(p)) if p.as_char() == '!');
                    // `env` is also a path segment (`std::env::var`): allowed there
                    let in_path = is_colon(toks.get(k + 1)) || (k > 0 && is_colon(toks.get(k - 1)));
                    if name == "env" && !bang && in_path {
                        continue;
                    }
                    hits.push((id.span(), format!("`{name}`")));
                }
                TokenTree::Punct(p) if p.as_char() == '#' => {
                    let mut j = k + 1;
                    if matches!(toks.get(j), Some(TokenTree::Punct(q)) if q.as_char() == '!') {
                        j += 1;
                    }
                    if let Some(TokenTree::Group(g)) = toks.get(j) {
                        if g.delimiter() == Delimiter::Bracket && attr_has_path(g.stream()) {
                            hits.push((g.span(), "the `path` attribute".to_string()));
                        }
                    }
                }
                TokenTree::Group(g) => walk(g.stream(), hits),
                _ => {}
            }
        }
    }
    fn attr_has_path(ts: TokenStream) -> bool {
        let toks: Vec<TokenTree> = ts.into_iter().collect();
        toks.iter().enumerate().any(|(k, t)| match t {
            TokenTree::Ident(id) => {
                ident_name(id) == "path"
                    && matches!(toks.get(k + 1), Some(TokenTree::Punct(p)) if p.as_char() == '=')
            }
            TokenTree::Group(g) => attr_has_path(g.stream()),
            _ => false,
        })
    }

    let mut diags = Vec::new();
    for f in inline_fns {
        let Ok(ts) = f.body_code.parse::<TokenStream>() else {
            continue; // rustc reports the syntax error with its own mapping
        };
        let mut hits = Vec::new();
        walk(ts, &mut hits);
        for (span, what) in hits {
            // the body is ASCII (OXS-E0018), so columns are bytes
            let lc = span.start();
            let off: usize = f
                .body_code
                .split_inclusive('\n')
                .take(lc.line.saturating_sub(1))
                .map(str::len)
                .sum::<usize>()
                + lc.column;
            let lo = f.body_span.lo + 1 + off as u32;
            let hi = lo + what.trim_matches('`').len().min(64) as u32;
            let pos_at = |b: u32| -> Pos {
                oxs_sources.get(&f.file_display).map_or(
                    Pos { byte: b, line: 1, col: 1, utf16: 1 },
                    |sf| {
                        let (line, col, utf16) = sf.pos(b);
                        Pos { byte: b, line, col, utf16 }
                    },
                )
            };
            diags.push(Diag {
                code: "OXS-E0414".to_string(),
                severity: "error",
                message: format!(
                    "in `rust function {}`: {what} reads files or environment variables of the building machine at compile time, which an inline `rust function` may not do; pass the data in as a parameter (or move the code into a local crate, whose notice says what it runs)",
                    f.fn_name
                ),
                file: f.file_display.clone(),
                range: Range { start: pos_at(lo), end: pos_at(hi) },
                fixes: Vec::new(),
            });
        }
    }
    (!diags.is_empty()).then_some(diags)
}

/// BA-8N3-05, the complete check: rustc's dep-info of the inline crate lists every file it read and every
/// environment variable `env!` / `option_env!` looked at, whatever macro produced the read (the token filter
/// above misses a `path` attribute assembled by `macro_rules!` from forwarded tokens). The inline crate may
/// depend on its own `src/lib.rs` only. Returns the refusal text.
fn inline_dep_info_violation(cargo_stdout: &[u8], ws_dir: &Path) -> Option<String> {
    let inline_src = fs::canonicalize(ws_dir.join("inline/src")).unwrap_or_else(|_| ws_dir.join("inline/src"));
    let mut found_dep_info = false;
    for line in String::from_utf8_lossy(cargo_stdout).lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if v.get("reason").and_then(serde_json::Value::as_str) != Some("compiler-artifact")
            || v.pointer("/target/name").and_then(serde_json::Value::as_str) != Some("oxiscript_inline_rust")
        {
            continue;
        }
        let files = v.get("filenames").and_then(serde_json::Value::as_array).map_or(&[][..], Vec::as_slice);
        for f in files.iter().filter_map(serde_json::Value::as_str) {
            let p = Path::new(f);
            let Some(stem) = p.file_stem().and_then(|x| x.to_str()) else { continue };
            let d = p.with_file_name(format!("{}.d", stem.strip_prefix("lib").unwrap_or(stem)));
            let Ok(text) = fs::read_to_string(&d) else { continue };
            found_dep_info = true;
            for l in text.lines() {
                if let Some(rest) = l.strip_prefix("# env-dep:") {
                    let name = rest.split('=').next().unwrap_or(rest);
                    return Some(format!(
                        "an inline `rust function` read the environment variable `{name}` of the building machine at compile time (`env!` / `option_env!`, possibly through a macro); pass the value in as a parameter"
                    ));
                }
                if l.starts_with('#') || l.trim().is_empty() {
                    continue;
                }
                let Some((_, deps)) = l.split_once(": ") else { continue };
                for dep in deps.split_whitespace() {
                    // rustc runs in the workspace root, so its own sources are listed relative to it
                    let dp = if Path::new(dep).is_absolute() { PathBuf::from(dep) } else { ws_dir.join(dep) };
                    let ok = dp.starts_with("/oxi-bridge/inline/src")
                        || fs::canonicalize(&dp).is_ok_and(|c| c.starts_with(&inline_src));
                    if !ok {
                        return Some(
                            "an inline `rust function` made the compiler read a file outside the block (`include*!` or a `#[path]` module, possibly built by a macro); pass the data in as a parameter or move the code into a local crate".to_string(),
                        );
                    }
                }
            }
        }
    }
    if found_dep_info {
        None
    } else {
        Some("cannot verify what the inline `rust function` crate read at compile time (no dep-info from cargo); refusing to link it".to_string())
    }
}

/// Operator choice from the command line (`--allow-unsafe-link <spec>`, repeatable): local crates whose `unsafe`
/// may link into the module without an `oxi.toml` entry. Set once by `main`.
pub static OPERATOR_ALLOW_UNSAFE: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// The crates that may link with `unsafe`: the manifest's `[rust] allow_unsafe_link` plus the operator's flag.
pub fn effective_unsafe_allow(manifest_list: &[String]) -> Vec<String> {
    let mut v: Vec<String> = manifest_list.to_vec();
    v.extend(OPERATOR_ALLOW_UNSAFE.get().cloned().unwrap_or_default());
    v.sort();
    v.dedup();
    v
}

/// The packages of a local crate's graph that make linking it a choice: `unsafe` (or unknown) in a package
/// that is not one of the vetted bundled crates. Until 8.Capsule exists, such a crate is "capsule by default"
/// but there is no capsule yet, so linking it into the module needs the explicit opt-in.
pub fn unsafe_needing_choice(lc: &LocalCrateSpec) -> Vec<String> {
    let v = crate::rust_audit::unvetted_unsafe(&lc.audit.pkgs, &crate::rustnotice::is_vetted);
    crate::rust_audit::unsafe_names(&v)
}

/// `OXS-E0436` for every local crate that needs the choice and was not given it.
pub fn unsafe_link_refusals(locals: &[LocalCrateSpec], allow: &[String], file: &str) -> Vec<Diag> {
    locals
        .iter()
        .filter_map(|lc| {
            let names = unsafe_needing_choice(lc);
            if names.is_empty() || allow.iter().any(|a| a == &lc.spec) {
                return None;
            }
            Some(diag_with_code(
                file,
                "OXS-E0436",
                "error",
                format!(
                    "local Rust crate `rust:{}` contains `unsafe` ({}); crates with `unsafe` run in a capsule by default (8.Capsule, not available yet) and may link into the program's module only by an explicit choice: add `allow_unsafe_link = [\"{}\"]` to `[rust]` in oxi.toml (or pass `--allow-unsafe-link {}` to `oxi`)",
                    lc.spec,
                    names.join(", "),
                    lc.spec,
                    lc.spec
                ),
            ))
        })
        .collect()
}

/// `OXS-W0433` notes for the crates linked by that choice.
pub fn unsafe_link_warnings(locals: &[LocalCrateSpec], allow: &[String]) -> Vec<String> {
    locals
        .iter()
        .filter_map(|lc| {
            let names = unsafe_needing_choice(lc);
            if names.is_empty() || !allow.iter().any(|a| a == &lc.spec) {
                return None;
            }
            Some(format!(
                "warning[OXS-W0433]: `rust:{}` is linked into the program's module by explicit choice although it contains `unsafe` ({}): a bug in that code can corrupt this module's memory (it would run in a capsule (isolate, D-63) by default)",
                lc.spec,
                names.join(", ")
            ))
        })
        .collect()
}

/// Format trust-model detail lines for local crates and `"inline"`. `allowed`: the crate is in the allow list.
pub fn notice_line_for_local_crate(lc: &LocalCrateSpec, allowed: bool) -> String {
    let deps = if lc.audit.dep_summaries.is_empty() {
        "no external dependencies".to_string()
    } else {
        lc.audit.dep_summaries.join(", ")
    };
    let build_note = if lc.audit.has_build_script {
        "BUILD SCRIPT runs natively"
    } else {
        "no build script"
    };
    let pm_note = if lc.audit.proc_macros.is_empty() {
        "no proc-macro".to_string()
    } else {
        format!("PROC-MACROS ({}) run natively", lc.audit.proc_macros.join(", "))
    };
    let needing = unsafe_needing_choice(lc);
    let unsafe_note = if lc.audit.unsafe_crates.is_empty() {
        format!("no `unsafe` in {} linked crates", lc.audit.pkgs.len())
    } else if needing.is_empty() {
        format!("`unsafe` only in vetted bundled crates ({})", lc.audit.unsafe_crates.join(", "))
    } else if allowed {
        format!("`unsafe` in {}: capsule by default, linked into the module by explicit choice", needing.join(", "))
    } else {
        format!("`unsafe` in {}: capsule by default, linking needs `allow_unsafe_link` (OXS-E0436)", needing.join(", "))
    };
    format!(
        "rust:{} = {} v{} ({deps}; {build_note}; {pm_note}; {unsafe_note})",
        lc.spec, lc.audit.pkg_name, lc.audit.pkg_version
    )
}

fn format_cargo_stderr_diagnostic(stderr_str: &str, local_crates: &[LocalCrateSpec]) -> String {
    let is_lock_or_offline = stderr_str.contains("cannot update the lock file")
        || stderr_str.contains("--locked")
        || stderr_str.contains("--offline")
        || stderr_str.contains("no matching package named")
        || stderr_str.contains("failed to select a version")
        || stderr_str.contains("failed to load source for dependency");
    if !is_lock_or_offline {
        return format!("Rust build failed: {stderr_str}");
    }
    // Drop Cargo's generic advice to remove `--locked`: OxiScript builds strictly offline and locked.
    let cleaned_lines: Vec<&str> = stderr_str
        .lines()
        .filter(|l| !l.trim_start().starts_with("help: to generate the lock file without accessing the network"))
        .collect();
    let reason = cleaned_lines.join("\n");
    if local_crates.is_empty() {
        return format!(
            "Rust bridge build failed in offline `--locked --offline` mode (no network access is performed): {reason}\n\
             hint: if bundled crate dependencies changed, refresh `oxiscript/oxiscript-cli/rust-bridge.lock` with `cargo run -p oxiscript-cli --example sync_rust_bridge_lock`."
        );
    }
    let specs: Vec<&str> = local_crates.iter().map(|c| c.spec.as_str()).collect();
    format!(
        "local Rust crate(s) ({}) need a dependency or feature set that does not match OxiScript's embedded bridge lockfile or offline Cargo cache (`--locked --offline`, no network access is performed): {reason}\n\
         hint: ensure each local crate's `Cargo.lock` is up to date (`cargo generate-lockfile`), fetch its dependencies offline (`cargo fetch --locked --target wasm32-unknown-unknown` inside the crate directory), and keep shared dependencies/features compatible with the embedded `rust-bridge.lock` (or depend only on `core`/`std` and bundled crates).",
        specs.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wasm_with_exports(names: &[&str]) -> Vec<u8> {
        // type section (one `() -> ()`), function section, export section (all function exports), code section
        let mut w = vec![0, b'a', b's', b'm', 1, 0, 0, 0];
        w.extend_from_slice(&[1, 4, 1, 0x60, 0, 0]);
        w.extend_from_slice(&[3, 2, 1, 0]);
        let mut ex = vec![u8::try_from(names.len()).unwrap()];
        for n in names {
            ex.push(u8::try_from(n.len()).unwrap());
            ex.extend_from_slice(n.as_bytes());
            ex.extend_from_slice(&[0, 0]);
        }
        w.push(7);
        w.push(u8::try_from(ex.len()).unwrap());
        w.extend_from_slice(&ex);
        w.extend_from_slice(&[10, 4, 1, 2, 0, 0x0b]);
        w
    }

    #[test]
    fn export_whitelist_accepts_abi_bundled_and_this_builds_user_symbols_only() {
        let sig = IrSig { params: vec![], rets: vec![] };
        let user = vec![("oxb_u_mine".to_string(), sig, "./crates/x".to_string())];
        let ok = wasm_with_exports(&["oxi_alloc", "oxi_rt_init", "oxb_u_mine", "oxb_take_i32", "oxb_regex_find"]);
        assert_eq!(wasm_export_names(&ok).unwrap().len(), 5);
        assert!(check_export_whitelist(&ok, &user, &["regex".to_string()]).is_ok());
        // a bundled export of a crate the build did not opt into
        let e = check_export_whitelist(&ok, &user, &[]).unwrap_err();
        assert!(e.contains("oxb_regex_find") && e.contains("OXS-E0437"), "{e}");
        // an oxb_u_ symbol of another build, a raw symbol, and a shadow of a runtime-looking name
        for bad in ["oxb_u_other", "evil", "oxi_not_in_the_abi", "oxb_unknown_thing"] {
            let w = wasm_with_exports(&["oxi_alloc", bad]);
            let e = check_export_whitelist(&w, &user, &[]).unwrap_err();
            assert!(e.contains(bad), "{bad}: {e}");
        }
        assert!(wasm_export_names(b"not wasm").is_err());
    }

    #[test]
    fn rust_bridge_lock_matches_workspace_lock_for_all_bundled_crates() {
        let bridge_pkgs = parse_lock_packages(RUST_BRIDGE_LOCK).expect("parse rust-bridge.lock");
        let ws_lock = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock"),
        )
        .expect("read workspace Cargo.lock");
        let ws_pkgs = parse_lock_packages(&ws_lock).expect("parse workspace Cargo.lock");

        let mut ws_by_key: HashMap<(&str, &str), &LockPkg> = HashMap::new();
        for p in &ws_pkgs {
            if p.source.is_some() {
                ws_by_key.insert((p.name.as_str(), p.version.as_str()), p);
            }
        }

        // Every registry package in rust-bridge.lock must match the workspace Cargo.lock
        // (same version and checksum, so CI offline caches match).
        let mut bridge_reg_count = 0usize;
        for p in &bridge_pkgs {
            if p.source.is_none() {
                continue;
            }
            bridge_reg_count += 1;
            let ws_p = ws_by_key.get(&(p.name.as_str(), p.version.as_str())).unwrap_or_else(|| {
                panic!(
                    "rust-bridge.lock package `{} {}` is missing from workspace Cargo.lock; refresh with `cargo run -p oxiscript-cli --example sync_rust_bridge_lock`",
                    p.name, p.version
                )
            });
            assert_eq!(
                p.checksum, ws_p.checksum,
                "checksum mismatch for `{} {}` between rust-bridge.lock and Cargo.lock; refresh with `cargo run -p oxiscript-cli --example sync_rust_bridge_lock`",
                p.name, p.version
            );
        }
        assert!(bridge_reg_count > 30, "unexpectedly few registry packages in rust-bridge.lock");

        // All 14 external bundled crates must be present in oxiscript-inline-rust and oxiscript-rtbridge.
        let inline_pkg = bridge_pkgs
            .iter()
            .find(|p| p.name == "oxiscript-inline-rust")
            .expect("oxiscript-inline-rust missing from rust-bridge.lock");
        let rtb_pkg = bridge_pkgs
            .iter()
            .find(|p| p.name == "oxiscript-rtbridge")
            .expect("oxiscript-rtbridge missing from rust-bridge.lock");
        for b in crate::rust_bridge_tpl::BUNDLED_CRATES {
            for &dep in b.lock_pkg_names {
                assert!(
                    inline_pkg.dependencies.iter().any(|d| d.split(' ').next() == Some(dep)),
                    "oxiscript-inline-rust in rust-bridge.lock is missing `{dep}` (refresh with `cargo run -p oxiscript-cli --example sync_rust_bridge_lock`)"
                );
                assert!(
                    rtb_pkg.dependencies.iter().any(|d| d.split(' ').next() == Some(dep)),
                    "oxiscript-rtbridge in rust-bridge.lock is missing `{dep}` (refresh with `cargo run -p oxiscript-cli --example sync_rust_bridge_lock`)"
                );
            }
        }

        // Vendor crate versions in rust-bridge.lock must match current Cargo.toml versions.
        let cli_ver = env!("CARGO_PKG_VERSION");
        for vendor in [
            "oxiscript-rc",
            "oxiscript-rtbridge",
            "oxi-bindgen",
            "oxi-bindgen-macros",
            "oxi-bindgen-schema",
        ] {
            let vp = bridge_pkgs
                .iter()
                .find(|p| p.name == vendor)
                .unwrap_or_else(|| panic!("{vendor} missing from rust-bridge.lock"));
            assert_eq!(
                vp.version, cli_ver,
                "{vendor} version in rust-bridge.lock ({}) != workspace version ({cli_ver}); refresh with `cargo run -p oxiscript-cli --example sync_rust_bridge_lock`",
                vp.version
            );
        }
    }
}
