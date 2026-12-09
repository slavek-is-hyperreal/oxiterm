//! Local Rust crates (`rust:./crates/<name>`) and inline `rust function` blocks (Stage 8.N part 3a).
//!
//! Architectural boundary for parallel work (`oxi-bindgen`): [`RustCrateInspector`] produces
//! [`LocalCrateSpec`] (function signatures, bridge `oxb_u_*` symbols, trust-model audit metadata,
//! and generated OxiScript shim text). Replacing [`SynCrateInspector`] with an `oxi-bindgen`-backed
//! inspector requires no changes to `oxiscript-check`, `oxiscript-lower`, or `oxiscript-wasm`.

use crate::project::{read_regular, MAX_SOURCE_BYTES};
use crate::report::{Diag, Pos, Range, SlashPath};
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
    pub unsafe_crates: Vec<String>,
    pub dep_summaries: Vec<String>,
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

fn source_uses_unsafe(src: &str) -> bool {
    let bytes = src.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"unsafe") {
            let before_ok = i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            let after_i = i + 6;
            let after_ok = after_i >= bytes.len()
                || !(bytes[after_i].is_ascii_alphanumeric() || bytes[after_i] == b'_');
            if before_ok && after_ok {
                return true;
            }
        }
        i += 1;
    }
    false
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
        let audit = inspect_cargo_metadata(&dir, &pkg_name, &pkg_version, &rs_sources, spec)?;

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
    rs_sources: &[(String, String)],
    spec: &str,
) -> Result<CrateAudit, String> {
    let out = Command::new("cargo")
        .current_dir(cargo_cwd())
        .arg("metadata")
        .arg("--manifest-path")
        .arg(crate_dir.join("Cargo.toml"))
        .arg("--locked")
        .arg("--offline")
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

    if rs_sources.iter().any(|(_, s)| source_uses_unsafe(s)) {
        audit.unsafe_crates.push(pkg_name.to_string());
    }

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
            if name != pkg_name {
                if let Some(manifest_path) = p.get("manifest_path").and_then(serde_json::Value::as_str) {
                    if let Some(dep_dir) = Path::new(manifest_path).parent() {
                        let dep_src = dep_dir.join("src");
                        if dep_src.is_dir() && dir_uses_unsafe(&dep_src) {
                            audit.unsafe_crates.push(name.to_string());
                        }
                    }
                }
            }
        }
    }
    audit.dep_summaries.sort();
    audit.dep_summaries.dedup();
    audit.unsafe_crates.sort();
    audit.unsafe_crates.dedup();
    audit.proc_macros.sort();
    audit.proc_macros.dedup();
    Ok(audit)
}

fn dir_uses_unsafe(dir: &Path) -> bool {
    let Ok(rd) = fs::read_dir(dir) else {
        return false;
    };
    for ent in rd.flatten() {
        let p = ent.path();
        if p.is_dir() {
            if dir_uses_unsafe(&p) {
                return true;
            }
        } else if p.extension().and_then(|s| s.to_str()) == Some("rs") {
            if let Ok(s) = fs::read_to_string(&p) {
                if source_uses_unsafe(&s) {
                    return true;
                }
            }
        }
    }
    false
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
// Workspace & Cargo.lock generation + wasm32 offline locked build
// ---------------------------------------------------------------------------

const RC_CARGO_TOML: &str = include_str!("../../oxiscript-rc/Cargo.toml");
const RC_BUILD_RS: &str = include_str!("../../oxiscript-rc/build.rs");
const RC_LIB_RS: &str = include_str!("../../oxiscript-rc/src/lib.rs");
const RC_HEAP_RS: &str = include_str!("../../oxiscript-rc/src/heap.rs");
const RC_RT_RS: &str = include_str!("../../oxiscript-rc/src/rt.rs");
const RC_SIM_RS: &str = include_str!("../../oxiscript-rc/src/sim.rs");
const RC_TESTKIT_RS: &str = include_str!("../../oxiscript-rc/src/testkit.rs");
const RC_WASM_RS: &str = include_str!("../../oxiscript-rc/src/wasm.rs");

const RTB_BUILD_RS: &str = include_str!("../../oxiscript-rtbridge/build.rs");
const RTB_LIB_RS: &str = include_str!("../../oxiscript-rtbridge/src/lib.rs");
const RTB_GLUE_RS: &str = include_str!("../../oxiscript-rtbridge/src/glue.rs");
const RTB_JSON_RS: &str = include_str!("../../oxiscript-rtbridge/src/json.rs");
const RTB_MINIZ_RS: &str = include_str!("../../oxiscript-rtbridge/src/miniz.rs");
const RTB_RX_RS: &str = include_str!("../../oxiscript-rtbridge/src/rx.rs");
const RTB_SELFTEST_RS: &str = include_str!("../../oxiscript-rtbridge/src/selftest.rs");
const RTB_SERDE_JSON_RS: &str = include_str!("../../oxiscript-rtbridge/src/serde_json_mod.rs");
const RTB_JIFF_RS: &str = include_str!("../../oxiscript-rtbridge/src/jiff_mod.rs");
const RTB_IMAGE_RS: &str = include_str!("../../oxiscript-rtbridge/src/image_mod.rs");
const RTB_GLAM_RS: &str = include_str!("../../oxiscript-rtbridge/src/glam_mod.rs");
const RTB_UNICODE_SEG_RS: &str = include_str!("../../oxiscript-rtbridge/src/unicode_seg_mod.rs");
const RTB_SEMVER_RS: &str = include_str!("../../oxiscript-rtbridge/src/semver_mod.rs");
const RTB_BASE64_RS: &str = include_str!("../../oxiscript-rtbridge/src/base64_mod.rs");
const RTB_HEX_RS: &str = include_str!("../../oxiscript-rtbridge/src/hex_mod.rs");
const RTB_SHA2_RS: &str = include_str!("../../oxiscript-rtbridge/src/sha2_mod.rs");
const RTB_CRC32_RS: &str = include_str!("../../oxiscript-rtbridge/src/crc32_mod.rs");
const RTB_URL_RS: &str = include_str!("../../oxiscript-rtbridge/src/url_mod.rs");
const RTB_OXI_ALGO_RS: &str = include_str!("../../oxiscript-rtbridge/src/oxi_algo_mod.rs");

const BG_CARGO_TOML: &str = include_str!("../../oxi-bindgen/Cargo.toml");
const BG_LIB_RS: &str = include_str!("../../oxi-bindgen/src/lib.rs");
const BG_ALLOC_GLUE_RS: &str = include_str!("../../oxi-bindgen/src/alloc_glue.rs");
const BG_CALLBACK_RS: &str = include_str!("../../oxi-bindgen/src/callback.rs");
const BG_CAP_RS: &str = include_str!("../../oxi-bindgen/src/cap.rs");
const BG_HANDLE_RS: &str = include_str!("../../oxi-bindgen/src/handle.rs");
const BG_META_RS: &str = include_str!("../../oxi-bindgen/src/meta.rs");
const BG_RT_RS: &str = include_str!("../../oxi-bindgen/src/rt.rs");
const BG_WIRE_RS: &str = include_str!("../../oxi-bindgen/src/wire.rs");

const BGM_CARGO_TOML: &str = include_str!("../../oxi-bindgen-macros/Cargo.toml");
const BGM_LIB_RS: &str = include_str!("../../oxi-bindgen-macros/src/lib.rs");
const BGM_GEN_RS: &str = include_str!("../../oxi-bindgen-macros/src/gen.rs");

const BGS_CARGO_TOML: &str = include_str!("../../oxi-bindgen-schema/Cargo.toml");
const BGS_LIB_RS: &str = include_str!("../../oxi-bindgen-schema/src/lib.rs");

const WORKSPACE_LOCK: &str = include_str!("../../../Cargo.lock");

fn strip_dev_deps(toml_src: &str) -> String {
    if let Some((head, _)) = toml_src.split_once("\n[dev-dependencies]") {
        format!("{head}\n")
    } else {
        toml_src.to_string()
    }
}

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

fn write_if_changed(path: &Path, content: &str) -> Result<(), String> {
    if let Ok(existing) = fs::read_to_string(path) {
        if existing == content {
            return Ok(());
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    fs::write(path, content).map_err(|e| format!("{}: {e}", path.display()))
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

fn collect_ws_closure(
    ws_pkgs: &[LockPkg],
    roots: &[&str],
    out: &mut BTreeMap<(String, String), LockPkg>,
) {
    let mut by_name: HashMap<&str, Vec<&LockPkg>> = HashMap::new();
    for p in ws_pkgs {
        by_name.entry(&p.name).or_default().push(p);
    }
    let mut stack: Vec<String> = roots.iter().map(|s| (*s).to_string()).collect();
    let mut visited: BTreeSet<(String, String)> = BTreeSet::new();
    while let Some(spec) = stack.pop() {
        let (name, ver_opt) = spec.split_once(' ').map_or((spec.as_str(), None), |(n, v)| (n, Some(v)));
        let Some(cands) = by_name.get(name) else {
            continue;
        };
        for p in cands {
            if let Some(v) = ver_opt {
                if p.version != v {
                    continue;
                }
            } else if p.source.is_none() {
                continue;
            }
            if !visited.insert((p.name.clone(), p.version.clone())) {
                continue;
            }
            out.insert((p.name.clone(), p.version.clone()), (*p).clone());
            for d in &p.dependencies {
                stack.push(d.clone());
            }
            if ver_opt.is_none() {
                break;
            }
        }
    }
}

fn build_rtbridge_cargo_toml(bundled_features: &[String]) -> String {
    let has = |feat: &str| bundled_features.iter().any(|b| b == feat);
    let need_miniz = has("miniz") || has("miniz_oxide");
    let need_regex = has("regex");
    let need_json = has("json");
    let need_serde_json_ext = has("serde_json");
    let need_jiff = has("jiff");
    let need_image = has("image");
    let need_glam = has("glam");
    let need_unicode = has("unicode_segmentation");
    let need_semver = has("semver");
    let need_base64 = has("base64");
    let need_hex = has("hex");
    let need_sha2 = has("sha2");
    let need_crc32 = has("crc32fast");
    let need_url = has("url");

    let mut s = String::from(
        "[package]\nname = \"oxiscript-rtbridge\"\nversion = \"0.0.70\"\nedition = \"2021\"\nlicense = \"MIT OR Apache-2.0\"\npublish = false\n\n[lib]\ncrate-type = [\"cdylib\", \"rlib\"]\n\n[features]\ndefault = []\nstd = [\"oxi-bindgen/std\", \"oxiscript-rc/no-panic-handler\"]\nstd-bridge = [\"oxiscript-rc/no-panic-handler\"]\nselftest = []\noxi_algo = []\n",
    );
    if need_miniz {
        s.push_str("miniz = [\"dep:miniz_oxide\"]\n");
    }
    if need_regex {
        s.push_str("regex = [\"dep:regex\"]\n");
    }
    if need_json {
        s.push_str("json = [\"dep:serde_json\"]\n");
    }
    if need_serde_json_ext {
        s.push_str("serde_json_ext = [\"dep:serde_json\", \"dep:serde\"]\n");
    }
    if need_jiff {
        s.push_str("jiff = [\"dep:jiff\"]\n");
    }
    if need_image {
        s.push_str("image = [\"dep:image\", \"std\"]\n");
    }
    if need_glam {
        s.push_str("glam = [\"dep:glam\"]\n");
    }
    if need_unicode {
        s.push_str("unicode_segmentation = [\"dep:unicode-segmentation\"]\n");
    }
    if need_semver {
        s.push_str("semver = [\"dep:semver\"]\n");
    }
    if need_base64 {
        s.push_str("base64 = [\"dep:base64\"]\n");
    }
    if need_hex {
        s.push_str("hex = [\"dep:hex\"]\n");
    }
    if need_sha2 {
        s.push_str("sha2 = [\"dep:sha2\"]\n");
    }
    if need_crc32 {
        s.push_str("crc32fast = [\"dep:crc32fast\"]\n");
    }
    if need_url {
        s.push_str("url = [\"dep:url\"]\n");
    }
    s.push_str(
        "\n[dependencies]\noxiscript-rc = { path = \"../oxiscript-rc\", features = [\"no-default-stack\"] }\noxi-bindgen = { path = \"../oxi-bindgen\" }\n",
    );
    if need_miniz {
        s.push_str("miniz_oxide = { version = \"0.8\", default-features = false, features = [\"with-alloc\"], optional = true }\n");
    }
    if need_regex {
        s.push_str("regex = { version = \"1.13\", default-features = false, features = [\"unicode\", \"perf\"], optional = true }\n");
    }
    if need_json || need_serde_json_ext {
        s.push_str("serde_json = { version = \"1\", default-features = false, features = [\"alloc\"], optional = true }\n");
    }
    if need_serde_json_ext {
        s.push_str("serde = { version = \"1\", default-features = false, features = [\"derive\", \"alloc\"], optional = true }\n");
    }
    if need_jiff {
        s.push_str("jiff = { version = \"0.2\", default-features = false, features = [\"alloc\", \"tzdb-bundle-always\"], optional = true }\n");
    }
    if need_image {
        s.push_str("image = { version = \"0.25\", default-features = false, features = [\"png\", \"jpeg\", \"gif\", \"bmp\"], optional = true }\n");
    }
    if need_glam {
        s.push_str("glam = { version = \"0.29\", default-features = false, features = [\"nostd-libm\"], optional = true }\n");
    }
    if need_unicode {
        s.push_str("unicode-segmentation = { version = \"1.13\", optional = true }\n");
    }
    if need_semver {
        s.push_str("semver = { version = \"1.0\", default-features = false, optional = true }\n");
    }
    if need_base64 {
        s.push_str("base64 = { version = \"0.22\", default-features = false, features = [\"alloc\"], optional = true }\n");
    }
    if need_hex {
        s.push_str("hex = { version = \"0.4\", default-features = false, features = [\"alloc\"], optional = true }\n");
    }
    if need_sha2 {
        s.push_str("sha2 = { version = \"0.10\", default-features = false, optional = true }\n");
    }
    if need_crc32 {
        s.push_str("crc32fast = { version = \"1.5\", default-features = false, optional = true }\n");
    }
    if need_url {
        s.push_str("url = { version = \"2.5\", default-features = false, optional = true }\n");
    }
    s
}

fn build_combined_cargo_lock(
    local_crates: &[LocalCrateSpec],
    bundled_features: &[String],
    has_inline: bool,
) -> Result<String, String> {
    let ws_pkgs = parse_lock_packages(WORKSPACE_LOCK)?;
    let mut registry_pkgs: BTreeMap<(String, String), LockPkg> = BTreeMap::new();

    let has = |feat: &str| bundled_features.iter().any(|b| b == feat);
    let mut roots: Vec<&str> = vec!["dlmalloc", "proc-macro2", "quote", "syn 2.0.119"];
    let mut rtb_deps = vec!["oxi-bindgen".to_string(), "oxiscript-rc".to_string()];
    if has("miniz") || has("miniz_oxide") {
        roots.push("miniz_oxide 0.8.9");
        rtb_deps.push("miniz_oxide 0.8.9".to_string());
    }
    if has("regex") {
        roots.push("regex");
        rtb_deps.push("regex".to_string());
    }
    if has("json") || has("serde_json") {
        roots.push("serde_json");
        rtb_deps.push("serde_json".to_string());
    }
    if has("serde_json") {
        roots.push("serde");
        rtb_deps.push("serde".to_string());
    }
    if has("jiff") {
        roots.push("jiff");
        rtb_deps.push("jiff".to_string());
    }
    if has("image") {
        roots.push("image");
        rtb_deps.push("image".to_string());
    }
    if has("glam") {
        roots.push("glam");
        rtb_deps.push("glam".to_string());
    }
    if has("unicode_segmentation") {
        roots.push("unicode-segmentation");
        rtb_deps.push("unicode-segmentation".to_string());
    }
    if has("semver") {
        roots.push("semver");
        rtb_deps.push("semver".to_string());
    }
    if has("base64") {
        roots.push("base64 0.22.1");
        rtb_deps.push("base64 0.22.1".to_string());
    }
    if has("hex") {
        roots.push("hex");
        rtb_deps.push("hex".to_string());
    }
    if has("sha2") {
        roots.push("sha2 0.10.9");
        rtb_deps.push("sha2 0.10.9".to_string());
    }
    if has("crc32fast") {
        roots.push("crc32fast");
        rtb_deps.push("crc32fast".to_string());
    }
    if has("url") {
        roots.push("url");
        rtb_deps.push("url".to_string());
    }

    collect_ws_closure(&ws_pkgs, &roots, &mut registry_pkgs);
    if !has("image") {
        if let Some(m) = registry_pkgs.get_mut(&("miniz_oxide".to_string(), "0.8.9".to_string())) {
            m.dependencies.retain(|d| !d.starts_with("simd-adler32"));
        }
    }
    if !has("serde_json") {
        for ((name, _), pkg) in &mut registry_pkgs {
            if name == "serde" || name == "serde_core" {
                pkg.dependencies.retain(|d| !d.starts_with("serde_derive"));
            }
        }
        if let Some(u) = registry_pkgs.values_mut().find(|p| p.name == "url") {
            u.dependencies.retain(|d| !d.starts_with("serde"));
        }
        if let Some(sv) = registry_pkgs.values_mut().find(|p| p.name == "smallvec") {
            sv.dependencies.retain(|d| !d.starts_with("serde"));
        }
    }
    if let Some(img) = registry_pkgs.values_mut().find(|p| p.name == "image") {
        img.dependencies.retain(|d| {
            !matches!(
                d.split_once(' ').map_or(d.as_str(), |(n, _)| n),
                "exr" | "image-webp" | "qoi" | "ravif" | "rayon" | "tiff"
            )
        });
    }
    if let Some(f2) = registry_pkgs.values_mut().find(|p| p.name == "flate2") {
        f2.dependencies.retain(|d| !d.starts_with("zlib-rs"));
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
            if p.source.is_some() {
                // Qualify unqualified deps if multiple versions might appear after merge
                for d in &mut p.dependencies {
                    if !d.contains(' ') {
                        if let Some(vs) = local_versions_by_name.get(d) {
                            if vs.len() == 1 {
                                *d = format!("{d} {}", vs[0]);
                            }
                        }
                    }
                }
                registry_pkgs
                    .entry((p.name.clone(), p.version.clone()))
                    .and_modify(|existing| {
                        for d in &p.dependencies {
                            if !existing.dependencies.contains(d) {
                                existing.dependencies.push(d.clone());
                            }
                        }
                    })
                    .or_insert(p);
            } else if p.name == lc.pkg_name {
                for d in &mut p.dependencies {
                    if !d.contains(' ') {
                        if let Some(vs) = local_versions_by_name.get(d) {
                            if vs.len() == 1 {
                                *d = format!("{d} {}", vs[0]);
                            }
                        }
                    }
                }
                local_pkg_entries.push(p);
            } else {
                return Err(format!(
                    "local crate `{}` depends on local path package `{}`; inline all helper crates inside `crates/` or keep external dependencies registry-locked",
                    lc.spec, p.name
                ));
            }
        }
    }

    // Prune any registry packages no longer reachable.
    let mut active_registry: BTreeMap<(String, String), LockPkg> = BTreeMap::new();
    let mut stack: Vec<String> = roots.iter().map(|s| (*s).to_string()).collect();
    for lc in &local_pkg_entries {
        stack.extend(lc.dependencies.iter().cloned());
    }
    let mut by_name: HashMap<String, Vec<LockPkg>> = HashMap::new();
    for p in registry_pkgs.into_values() {
        by_name.entry(p.name.clone()).or_default().push(p);
    }
    let mut visited: BTreeSet<(String, String)> = BTreeSet::new();
    while let Some(spec) = stack.pop() {
        let (name, ver_opt) = spec.split_once(' ').map_or((spec.as_str(), None), |(n, v)| (n, Some(v)));
        let Some(cands) = by_name.get(name) else {
            continue;
        };
        for p in cands {
            if let Some(v) = ver_opt {
                if p.version != v {
                    continue;
                }
            }
            if !visited.insert((p.name.clone(), p.version.clone())) {
                continue;
            }
            active_registry.insert((p.name.clone(), p.version.clone()), p.clone());
            for d in &p.dependencies {
                stack.push(d.clone());
            }
            if ver_opt.is_none() {
                break;
            }
        }
    }

    let mut all_pkgs: Vec<LockPkg> = active_registry.into_values().collect();
    all_pkgs.extend(local_pkg_entries);

    all_pkgs.push(LockPkg {
        name: "oxi-bindgen-schema".to_string(),
        version: "0.0.70".to_string(),
        source: None,
        checksum: None,
        dependencies: vec!["proc-macro2".to_string(), "syn 2.0.119".to_string()],
    });
    all_pkgs.push(LockPkg {
        name: "oxi-bindgen-macros".to_string(),
        version: "0.0.70".to_string(),
        source: None,
        checksum: None,
        dependencies: vec![
            "oxi-bindgen-schema".to_string(),
            "proc-macro2".to_string(),
            "quote".to_string(),
            "syn 2.0.119".to_string(),
        ],
    });
    all_pkgs.push(LockPkg {
        name: "oxi-bindgen".to_string(),
        version: "0.0.70".to_string(),
        source: None,
        checksum: None,
        dependencies: vec![
            "oxi-bindgen-macros".to_string(),
            "oxi-bindgen-schema".to_string(),
        ],
    });
    all_pkgs.push(LockPkg {
        name: "oxiscript-rc".to_string(),
        version: "0.0.70".to_string(),
        source: None,
        checksum: None,
        dependencies: vec!["dlmalloc".to_string()],
    });
    all_pkgs.push(LockPkg {
        name: "oxiscript-rtbridge".to_string(),
        version: "0.0.70".to_string(),
        source: None,
        checksum: None,
        dependencies: rtb_deps,
    });

    if has_inline {
        let mut inline_deps: Vec<String> = local_crates
            .iter()
            .map(|lc| lc.pkg_name.clone())
            .collect();
        for b in bundled_features {
            match b.as_str() {
                "miniz" | "miniz_oxide" => inline_deps.push("miniz_oxide 0.8.9".to_string()),
                "regex" => inline_deps.push("regex".to_string()),
                "json" => inline_deps.push("serde_json".to_string()),
                "serde_json" => {
                    inline_deps.push("serde_json".to_string());
                    inline_deps.push("serde".to_string());
                }
                "jiff" => inline_deps.push("jiff".to_string()),
                "image" => inline_deps.push("image".to_string()),
                "glam" => inline_deps.push("glam".to_string()),
                "unicode_segmentation" => inline_deps.push("unicode-segmentation".to_string()),
                "semver" => inline_deps.push("semver".to_string()),
                "base64" => inline_deps.push("base64 0.22.1".to_string()),
                "hex" => inline_deps.push("hex".to_string()),
                "sha2" => inline_deps.push("sha2 0.10.9".to_string()),
                "crc32fast" => inline_deps.push("crc32fast".to_string()),
                "url" => inline_deps.push("url".to_string()),
                _ => {}
            }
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
        .map(|lc| lc.pkg_name.clone())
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

    // Count versions per package name; strip `"name ver"` to `"name"` when unambiguous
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

/// The working directory of every `cargo` the toolchain starts (BA-8N3-04). Cargo reads
/// `.cargo/config.toml` from the working directory and all its parents, so the project directory
/// (whose config could set `build.rustc-wrapper`, `build.rustc`, `[source]` replacement or `[env]`)
/// and a shared temporary directory (`/tmp/.cargo/config.toml`, writable by any local user) must
/// never be it. The home directory's parents are system directories; its own `.cargo` is the user's.
fn cargo_cwd() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute() && h.is_dir())
        .unwrap_or_else(|| PathBuf::from("/"))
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

fn materialize_vendor(vendor_dir: &Path, bundled_features: &[String]) -> Result<(), String> {
    let rc_dir = vendor_dir.join("oxiscript-rc");
    write_if_changed(&rc_dir.join("Cargo.toml"), &strip_dev_deps(RC_CARGO_TOML))?;
    write_if_changed(&rc_dir.join("build.rs"), RC_BUILD_RS)?;
    write_if_changed(&rc_dir.join("src/lib.rs"), RC_LIB_RS)?;
    write_if_changed(&rc_dir.join("src/heap.rs"), RC_HEAP_RS)?;
    write_if_changed(&rc_dir.join("src/rt.rs"), RC_RT_RS)?;
    write_if_changed(&rc_dir.join("src/sim.rs"), RC_SIM_RS)?;
    write_if_changed(&rc_dir.join("src/testkit.rs"), RC_TESTKIT_RS)?;
    write_if_changed(&rc_dir.join("src/wasm.rs"), RC_WASM_RS)?;

    let rtb_dir = vendor_dir.join("oxiscript-rtbridge");
    write_if_changed(&rtb_dir.join("Cargo.toml"), &build_rtbridge_cargo_toml(bundled_features))?;
    write_if_changed(&rtb_dir.join("build.rs"), RTB_BUILD_RS)?;
    write_if_changed(&rtb_dir.join("src/lib.rs"), RTB_LIB_RS)?;
    write_if_changed(&rtb_dir.join("src/glue.rs"), RTB_GLUE_RS)?;
    write_if_changed(&rtb_dir.join("src/json.rs"), RTB_JSON_RS)?;
    write_if_changed(&rtb_dir.join("src/miniz.rs"), RTB_MINIZ_RS)?;
    write_if_changed(&rtb_dir.join("src/rx.rs"), RTB_RX_RS)?;
    write_if_changed(&rtb_dir.join("src/selftest.rs"), RTB_SELFTEST_RS)?;
    write_if_changed(&rtb_dir.join("src/serde_json_mod.rs"), RTB_SERDE_JSON_RS)?;
    write_if_changed(&rtb_dir.join("src/jiff_mod.rs"), RTB_JIFF_RS)?;
    write_if_changed(&rtb_dir.join("src/image_mod.rs"), RTB_IMAGE_RS)?;
    write_if_changed(&rtb_dir.join("src/glam_mod.rs"), RTB_GLAM_RS)?;
    write_if_changed(&rtb_dir.join("src/unicode_seg_mod.rs"), RTB_UNICODE_SEG_RS)?;
    write_if_changed(&rtb_dir.join("src/semver_mod.rs"), RTB_SEMVER_RS)?;
    write_if_changed(&rtb_dir.join("src/base64_mod.rs"), RTB_BASE64_RS)?;
    write_if_changed(&rtb_dir.join("src/hex_mod.rs"), RTB_HEX_RS)?;
    write_if_changed(&rtb_dir.join("src/sha2_mod.rs"), RTB_SHA2_RS)?;
    write_if_changed(&rtb_dir.join("src/crc32_mod.rs"), RTB_CRC32_RS)?;
    write_if_changed(&rtb_dir.join("src/url_mod.rs"), RTB_URL_RS)?;
    write_if_changed(&rtb_dir.join("src/oxi_algo_mod.rs"), RTB_OXI_ALGO_RS)?;

    let bindgen_dir = vendor_dir.join("oxi-bindgen");
    write_if_changed(&bindgen_dir.join("Cargo.toml"), BG_CARGO_TOML)?;
    write_if_changed(&bindgen_dir.join("src/lib.rs"), BG_LIB_RS)?;
    write_if_changed(&bindgen_dir.join("src/alloc_glue.rs"), BG_ALLOC_GLUE_RS)?;
    write_if_changed(&bindgen_dir.join("src/callback.rs"), BG_CALLBACK_RS)?;
    write_if_changed(&bindgen_dir.join("src/cap.rs"), BG_CAP_RS)?;
    write_if_changed(&bindgen_dir.join("src/handle.rs"), BG_HANDLE_RS)?;
    write_if_changed(&bindgen_dir.join("src/meta.rs"), BG_META_RS)?;
    write_if_changed(&bindgen_dir.join("src/rt.rs"), BG_RT_RS)?;
    write_if_changed(&bindgen_dir.join("src/wire.rs"), BG_WIRE_RS)?;

    let macros_dir = vendor_dir.join("oxi-bindgen-macros");
    write_if_changed(&macros_dir.join("Cargo.toml"), BGM_CARGO_TOML)?;
    write_if_changed(&macros_dir.join("src/lib.rs"), BGM_LIB_RS)?;
    write_if_changed(&macros_dir.join("src/gen.rs"), BGM_GEN_RS)?;

    let schema_dir = vendor_dir.join("oxi-bindgen-schema");
    write_if_changed(&schema_dir.join("Cargo.toml"), BGS_CARGO_TOML)?;
    write_if_changed(&schema_dir.join("src/lib.rs"), BGS_LIB_RS)?;
    Ok(())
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
    let mut hash_inputs: Vec<&[u8]> = vec![bundled_key.as_bytes()];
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

    materialize_vendor(&ws_dir.join("vendor"), bundled_features).map_err(wrap_err)?;

    let (_inline_src, inline_map) = if has_inline {
        let (src, map) = generate_inline_crate_src(inline_fns);
        let mut inline_cargo = String::from(
            "[package]\nname = \"oxiscript-inline-rust\"\nversion = \"0.0.1\"\nedition = \"2021\"\npublish = false\n\n[dependencies]\n",
        );
        // BA-8N3-12: `json` + `serde_json` (or `miniz` + `miniz_oxide`) name the same dependency; one line each
        let mut inline_deps: Vec<&str> = Vec::new();
        for b in bundled_features {
            match b.as_str() {
                "miniz" | "miniz_oxide" => inline_deps.push("miniz_oxide = { version = \"0.8\", default-features = false, features = [\"with-alloc\"] }\n"),
                "regex" => inline_deps.push("regex = { version = \"1.13\", default-features = false, features = [\"unicode\", \"perf\"] }\n"),
                "json" => inline_deps.push("serde_json = { version = \"1\", default-features = false, features = [\"alloc\"] }\n"),
                "serde_json" => {
                    inline_deps.push("serde_json = { version = \"1\", default-features = false, features = [\"alloc\"] }\n");
                    inline_deps.push("serde = { version = \"1\", default-features = false, features = [\"derive\", \"alloc\"] }\n");
                }
                "jiff" => inline_deps.push("jiff = { version = \"0.2\", default-features = false, features = [\"alloc\", \"tzdb-bundle-always\"] }\n"),
                "image" => inline_deps.push("image = { version = \"0.25\", default-features = false, features = [\"png\", \"jpeg\", \"gif\", \"bmp\"] }\n"),
                "glam" => inline_deps.push("glam = { version = \"0.29\", default-features = false, features = [\"nostd-libm\"] }\n"),
                "unicode_segmentation" => inline_deps.push("unicode-segmentation = \"1.13\"\n"),
                "semver" => inline_deps.push("semver = { version = \"1.0\", default-features = false }\n"),
                "base64" => inline_deps.push("base64 = { version = \"0.22\", default-features = false, features = [\"alloc\"] }\n"),
                "hex" => inline_deps.push("hex = { version = \"0.4\", default-features = false, features = [\"alloc\"] }\n"),
                "sha2" => inline_deps.push("sha2 = { version = \"0.10\", default-features = false }\n"),
                "crc32fast" => inline_deps.push("crc32fast = { version = \"1.5\", default-features = false }\n"),
                "url" => inline_deps.push("url = { version = \"2.5\", default-features = false }\n"),
                _ => {}
            }
        }
        inline_deps.sort_unstable();
        inline_deps.dedup();
        for line in inline_deps {
            inline_cargo.push_str(line);
        }
        for lc in local_crates {
            let p_slash = lc.dir.slash();
            let _ = writeln!(inline_cargo, "{} = {{ path = {:?} }}", lc.pkg_name, p_slash);
        }
        write_if_changed(&ws_dir.join("inline/Cargo.toml"), &inline_cargo).map_err(wrap_err)?;
        write_if_changed(&ws_dir.join("inline/src/lib.rs"), &src).map_err(wrap_err)?;
        (Some(src), map)
    } else {
        (None, Vec::new())
    };

    // Bridge cdylib crate (`oxiscript-user-bridge`)
    let mut rtb_feats: Vec<&str> = vec!["\"std-bridge\""];
    for b in bundled_features {
        match b.as_str() {
            "miniz" | "miniz_oxide" => rtb_feats.push("\"miniz\""),
            "regex" => rtb_feats.push("\"regex\""),
            "json" => rtb_feats.push("\"json\""),
            "serde_json" => rtb_feats.push("\"serde_json_ext\""),
            "jiff" => rtb_feats.push("\"jiff\""),
            "image" => rtb_feats.push("\"image\""),
            "glam" => rtb_feats.push("\"glam\""),
            "unicode_segmentation" => rtb_feats.push("\"unicode_segmentation\""),
            "semver" => rtb_feats.push("\"semver\""),
            "base64" => rtb_feats.push("\"base64\""),
            "hex" => rtb_feats.push("\"hex\""),
            "sha2" => rtb_feats.push("\"sha2\""),
            "crc32fast" => rtb_feats.push("\"crc32fast\""),
            "url" => rtb_feats.push("\"url\""),
            "oxi_algo" => rtb_feats.push("\"oxi_algo\""),
            _ => {}
        }
    }
    let mut bridge_cargo = format!(
        "[package]\nname = \"oxiscript-user-bridge\"\nversion = \"0.0.1\"\nedition = \"2021\"\npublish = false\n\n[lib]\ncrate-type = [\"cdylib\"]\n\n[dependencies]\noxiscript-rc = {{ path = \"../vendor/oxiscript-rc\", features = [\"no-default-stack\", \"no-panic-handler\"] }}\noxiscript-rtbridge = {{ path = \"../vendor/oxiscript-rtbridge\", features = [{}] }}\n",
        rtb_feats.join(", ")
    );
    if has_inline {
        bridge_cargo.push_str("oxiscript-inline-rust = { path = \"../inline\" }\n");
    }
    for lc in local_crates {
        let p_slash = lc.dir.slash();
        let _ = writeln!(bridge_cargo, "{} = {{ path = {:?} }}", lc.pkg_name, p_slash);
    }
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

    let mut members = vec![
        "\"bridge\"",
        "\"vendor/oxiscript-rc\"",
        "\"vendor/oxiscript-rtbridge\"",
        "\"vendor/oxi-bindgen\"",
        "\"vendor/oxi-bindgen-macros\"",
        "\"vendor/oxi-bindgen-schema\"",
    ];
    if has_inline {
        members.push("\"inline\"");
    }
    let root_toml = format!(
        "[workspace]\nresolver = \"2\"\nmembers = [{}]\n\n[profile.release]\nopt-level = \"s\"\nlto = false\n",
        members.join(", ")
    );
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
        scrub_precompiled_rustc_paths(&mut wasm);
        Ok((Some(CustomRuntime { wasm, exports }), extra_sources))
    } else {
        Ok((None, extra_sources))
    }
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
    let p = Pos {
        byte: 0,
        line: 1,
        col: 1,
        utf16: 1,
    };
    Diag {
        code: "OXS-E0414".to_string(),
        severity: "error",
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
            diags.push(simple_diag(&fallback, format!("Rust build failed: {stderr_str}")));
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

/// Format trust-model detail lines for local crates and `"inline"`.
pub fn notice_line_for_local_crate(lc: &LocalCrateSpec) -> String {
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
    let unsafe_note = if lc.audit.unsafe_crates.is_empty() {
        "no `unsafe` keyword found".to_string()
    } else {
        format!("`unsafe` in {}", lc.audit.unsafe_crates.join(", "))
    };
    format!(
        "rust:{} = {} v{} ({deps}; {build_note}; {pm_note}; {unsafe_note})",
        lc.spec, lc.audit.pkg_name, lc.audit.pkg_version
    )
}
