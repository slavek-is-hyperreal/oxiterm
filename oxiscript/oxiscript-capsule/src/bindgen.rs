//! Generates the OxiScript side of a capsule from its WIT file, the way `oxi-bindgen` does for Rust:
//! types for records, variants and enums, one typed function per exported WIT function that returns
//! `Result<T, CapsuleFailed>`, and the codec for the byte format of [`crate::wire`].
//!
//! The generated module imports the capsule's host interface (`host:capsule_<name>`, see
//! [`crate::provider`]) and is the only code that knows the wire format on the program's side.
//!
//! WIT to OxiScript: `bool` `bool`; `u8..u64` `u8..u64`; `s8..s64` `i8..i64`; `f32` `f32`; `f64` `f64`;
//! `string` `string`; `list<T>` `T[]`; `option<T>` `T | null` (not nested: `option<option<T>>` is refused);
//! `result<T, E>` `Result<T, E>` (a missing side is `bool`, always `true`); `record` a `struct`; `variant`
//! and `enum` a discriminated union on `kind` (the payload of a case is `value`). Names are camelCase
//! (functions, fields, cases, parameters) and PascalCase (types).

use crate::wit::{IntKind, Shape, Ty, TypeDef, Wit};
use std::collections::HashMap;
use std::fmt::Write;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BindgenError(pub String);

impl std::fmt::Display for BindgenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BindgenError {}

const RESERVED: &[&str] = &[
    "break", "case", "class", "const", "continue", "default", "do", "else", "enum", "export", "extends", "false", "for", "function", "if", "implements", "import", "interface", "let", "new", "null",
    "private", "readonly", "return", "static", "struct", "switch", "this", "true", "while", "type", "of", "in", "from", "as", "void", "var", "any", "undefined", "typeof", "instanceof", "throw", "try",
    "catch", "finally", "async", "await", "delete", "mutating", "law", "string", "bool", "number", "get", "set", "super", "public", "protected", "package", "yield", "with", "declare", "abstract",
    "is", "keyof", "readonly", "unknown", "never", "object", "symbol", "main",
];

/// Reserved names of the generated module itself.
const TAKEN: &[&str] = &["CapsuleFailed", "CapsuleFailKind", "capsuleRestart", "capsuleRunning", "capsuleLog", "Result", "Ok", "Err", "range"];

fn words(n: &str) -> Vec<&str> {
    n.split('-').filter(|w| !w.is_empty()).collect()
}

fn cap(w: &str) -> String {
    let mut c = w.chars();
    c.next().map_or_else(String::new, |f| f.to_ascii_uppercase().to_string() + c.as_str())
}

pub fn pascal(n: &str) -> String {
    words(n).into_iter().map(cap).collect()
}

fn esc(s: String) -> String {
    if RESERVED.contains(&s.as_str()) || s.starts_with('_') {
        format!("{s}_")
    } else {
        s
    }
}

pub fn camel(n: &str) -> String {
    let ws = words(n);
    let mut s = String::new();
    for (i, w) in ws.iter().enumerate() {
        if i == 0 {
            s.push_str(w);
        } else {
            s.push_str(&cap(w));
        }
    }
    esc(s)
}

struct Gen<'a> {
    wit: &'a Wit,
    helpers: Vec<String>,
    enc: HashMap<String, String>,
    dec: HashMap<String, String>,
    n: usize,
}

impl Gen<'_> {
    /// Follow aliases so two spellings of one type get one codec.
    fn norm(&self, t: &Ty) -> Ty {
        match t {
            Ty::List(i) => Ty::List(Box::new(self.norm(i))),
            Ty::Option(i) => Ty::Option(Box::new(self.norm(i))),
            Ty::Result(a, b) => Ty::Result(a.as_ref().map(|x| Box::new(self.norm(x))), b.as_ref().map(|x| Box::new(self.norm(x)))),
            Ty::Named(n) => match self.wit.def(n) {
                Some(TypeDef::Alias(a)) => self.norm(a),
                _ => t.clone(),
            },
            _ => t.clone(),
        }
    }

    fn nullable(&self, t: &Ty) -> bool {
        matches!(self.norm(t), Ty::Option(_))
    }

    /// The OxiScript type of a WIT type.
    fn oxs(&self, t: &Ty) -> Result<String, BindgenError> {
        Ok(match self.norm(t) {
            Ty::Bool => "bool".into(),
            Ty::U8 => "u8".into(),
            Ty::U16 => "u16".into(),
            Ty::U32 => "u32".into(),
            Ty::U64 => "u64".into(),
            Ty::S8 => "i8".into(),
            Ty::S16 => "i16".into(),
            Ty::S32 => "i32".into(),
            Ty::S64 => "i64".into(),
            Ty::F32 => "f32".into(),
            Ty::F64 => "f64".into(),
            Ty::String => "string".into(),
            Ty::List(i) => {
                let s = self.oxs(&i)?;
                if s.contains(" | ") {
                    format!("({s})[]")
                } else {
                    format!("{s}[]")
                }
            }
            Ty::Option(i) => {
                if self.nullable(&i) {
                    return Err(BindgenError("`option<option<T>>` (an option inside an option) cannot be written as `T | null`; wrap the inner option in a record".into()));
                }
                format!("{} | null", self.oxs(&i)?)
            }
            Ty::Result(a, b) => {
                let a = a.map_or_else(|| Ok("bool".to_string()), |x| self.oxs(&x))?;
                let b = b.map_or_else(|| Ok("bool".to_string()), |x| self.oxs(&x))?;
                format!("Result<{a}, {b}>")
            }
            Ty::Named(n) => pascal(&n),
        })
    }

    fn fresh(&mut self, p: &str) -> String {
        self.n += 1;
        format!("_{p}{}", self.n)
    }

    fn prim_enc(k: IntKind) -> &'static str {
        match k {
            IntKind::U8 => "_wU8",
            IntKind::U16 => "_wU16",
            IntKind::U32 => "_wU32",
            IntKind::U64 => "_wU64",
            IntKind::S8 => "_wI8",
            IntKind::S16 => "_wI16",
            IntKind::S32 => "_wI32",
            IntKind::S64 => "_wI64",
        }
    }

    fn prim_dec(k: IntKind) -> &'static str {
        match k {
            IntKind::U8 => "_rU8",
            IntKind::U16 => "_rU16",
            IntKind::U32 => "_rU32",
            IntKind::U64 => "_rU64",
            IntKind::S8 => "_rI8",
            IntKind::S16 => "_rI16",
            IntKind::S32 => "_rI32",
            IntKind::S64 => "_rI64",
        }
    }

    /// Name of the function `(w: _W, v: T): void` that writes a `T`.
    fn enc_fn(&mut self, t: &Ty) -> Result<String, BindgenError> {
        let t = self.norm(t);
        let wit = self.wit;
        match &t {
            Ty::Bool => return Ok("_wBool".into()),
            Ty::F32 => return Ok("_wF32".into()),
            Ty::F64 => return Ok("_wF64".into()),
            Ty::String => return Ok("_wStr".into()),
            _ => {}
        }
        if let Shape::Int(k) = wit.shape(&t) {
            return Ok(Self::prim_enc(k).into());
        }
        let key = format!("{t:?}");
        if let Some(n) = self.enc.get(&key) {
            return Ok(n.clone());
        }
        let name = self.fresh("e");
        self.enc.insert(key, name.clone());
        let ty = self.oxs(&t)?;
        let mut body = String::new();
        match &t {
            Ty::List(i) => {
                let inner = self.enc_fn(i)?;
                let _ = write!(body, "  _wU32(w, v.length as u32);\n  for (const x of v) {{\n    {inner}(w, x);\n  }}\n");
            }
            Ty::Option(i) => {
                let inner = self.enc_fn(i)?;
                let _ = write!(body, "  if (v === null) {{\n    _wU32(w, 0u32);\n  }} else {{\n    _wU32(w, 1u32);\n    {inner}(w, v);\n  }}\n");
            }
            Ty::Result(a, b) => {
                let _ = writeln!(body, "  switch (v.kind) {{");
                for (idx, (side, label, field)) in [(a, "ok", "value"), (b, "err", "error")].into_iter().enumerate() {
                    let _ = writeln!(body, "    case \"{label}\":\n      _wU32(w, {idx}u32);");
                    if let Some(x) = side {
                        let f = self.enc_fn(x)?;
                        let _ = writeln!(body, "      {f}(w, v.{field});");
                    }
                }
                body.push_str("  }\n");
            }
            Ty::Named(n) => match wit.def(n) {
                Some(TypeDef::Record(fs)) => {
                    for (fname, ft) in fs {
                        let f = self.enc_fn(ft)?;
                        let _ = writeln!(body, "  {f}(w, v.{});", camel(fname));
                    }
                }
                Some(TypeDef::Variant(cs)) => {
                    let _ = writeln!(body, "  switch (v.kind) {{");
                    for (idx, (cname, ct)) in cs.iter().enumerate() {
                        let _ = writeln!(body, "    case \"{}\":\n      _wU32(w, {idx}u32);", camel(cname));
                        if let Some(ct) = ct {
                            let f = self.enc_fn(ct)?;
                            let _ = writeln!(body, "      {f}(w, v.value);");
                        }
                    }
                    body.push_str("  }\n");
                }
                Some(TypeDef::Enum(cs)) => {
                    let _ = writeln!(body, "  switch (v.kind) {{");
                    for (idx, cname) in cs.iter().enumerate() {
                        let _ = writeln!(body, "    case \"{}\":\n      _wU32(w, {idx}u32);", camel(cname));
                    }
                    body.push_str("  }\n");
                }
                _ => return Err(BindgenError(format!("unknown type `{n}`"))),
            },
            _ => return Err(BindgenError(format!("internal: no codec for {t:?}"))),
        }
        self.helpers.push(format!("function {name}(w: _W, v: {ty}): void {{\n{body}}}\n"));
        Ok(name)
    }

    /// Name of the function `(r: _R): T` that reads a `T`.
    fn dec_fn(&mut self, t: &Ty) -> Result<String, BindgenError> {
        let t = self.norm(t);
        let wit = self.wit;
        match &t {
            Ty::Bool => return Ok("_rBool".into()),
            Ty::F32 => return Ok("_rF32".into()),
            Ty::F64 => return Ok("_rF64".into()),
            Ty::String => return Ok("_rStr".into()),
            _ => {}
        }
        if let Shape::Int(k) = wit.shape(&t) {
            return Ok(Self::prim_dec(k).into());
        }
        let key = format!("{t:?}");
        if let Some(n) = self.dec.get(&key) {
            return Ok(n.clone());
        }
        let name = self.fresh("d");
        self.dec.insert(key, name.clone());
        let ty = self.oxs(&t)?;
        let mut body = String::new();
        match &t {
            Ty::List(i) => {
                let inner = self.dec_fn(i)?;
                let _ = write!(body, "  const n = _rU32(r) as i32;\n  const out: {ty} = [];\n  for (const _i of range(0, n)) {{\n    out.push({inner}(r));\n  }}\n  return out;\n");
            }
            Ty::Option(i) => {
                let inner = self.dec_fn(i)?;
                let _ = write!(body, "  const tag = _rU32(r);\n  if (tag === 0u32) {{\n    return null;\n  }}\n  return {inner}(r);\n");
            }
            Ty::Result(a, b) => {
                let mut arms = Vec::new();
                for (side, ctor) in [(a, "Ok"), (b, "Err")] {
                    arms.push(match side {
                        Some(x) => format!("{ctor}({}(r))", self.dec_fn(x)?),
                        None => format!("{ctor}(true)"),
                    });
                }
                let _ = write!(body, "  const tag = _rU32(r);\n  if (tag === 0u32) {{\n    return {};\n  }}\n  return {};\n", arms[0], arms[1]);
            }
            Ty::Named(n) => match wit.def(n) {
                Some(TypeDef::Record(fs)) => {
                    let mut inits = Vec::new();
                    for (i, (fname, ft)) in fs.iter().enumerate() {
                        let f = self.dec_fn(ft)?;
                        let _ = writeln!(body, "  const f{i} = {f}(r);");
                        inits.push(format!("{}: f{i}", camel(fname)));
                    }
                    let _ = writeln!(body, "  return {{ {} }};", inits.join(", "));
                }
                Some(TypeDef::Variant(cs)) => {
                    let _ = writeln!(body, "  const tag = _rU32(r);");
                    for (idx, (cname, ct)) in cs.iter().enumerate() {
                        let value = match ct {
                            Some(ct) => format!("{{ kind: \"{}\", value: {}(r) }}", camel(cname), self.dec_fn(ct)?),
                            None => format!("{{ kind: \"{}\" }}", camel(cname)),
                        };
                        if idx + 1 == cs.len() {
                            let _ = writeln!(body, "  return {value};");
                        } else {
                            let _ = writeln!(body, "  if (tag === {idx}u32) {{\n    return {value};\n  }}");
                        }
                    }
                }
                Some(TypeDef::Enum(cs)) => {
                    let _ = writeln!(body, "  const tag = _rU32(r);");
                    for (idx, cname) in cs.iter().enumerate() {
                        let value = format!("{{ kind: \"{}\" }}", camel(cname));
                        if idx + 1 == cs.len() {
                            let _ = writeln!(body, "  return {value};");
                        } else {
                            let _ = writeln!(body, "  if (tag === {idx}u32) {{\n    return {value};\n  }}");
                        }
                    }
                }
                _ => return Err(BindgenError(format!("unknown type `{n}`"))),
            },
            _ => return Err(BindgenError(format!("internal: no codec for {t:?}"))),
        }
        self.helpers.push(format!("function {name}(r: _R): {ty} {{\n{body}}}\n"));
        Ok(name)
    }
}

const HEADER: &str = r#"// Generated by `oxi capsule bindgen` from the capsule's WIT file. Do not edit: run the command again.
// Wire format: docs/stages/8.Capsule/slice1.md. A call returns `Err(CapsuleFailed)` when the capsule
// trapped or ran out of fuel, memory or time; the calling program is unaffected.
import { bitsOf, bitsOfF32, fromBits, fromBitsF32 } from "std/math";
import { fromUtf8 } from "std/string";
"#;

const RUNTIME: &str = r#"
export enum CapsuleFailKind {
  Trap,
  OutOfFuel,
  OutOfMemory,
  TimeLimit,
  Abi,
  NotRunning,
  BadCall,
  Other,
}

export struct CapsuleFailed {
  kind: CapsuleFailKind;
  message: string;
}

class _W {
  buf: u8[];
  constructor() {
    this.buf = [];
  }
}

class _R {
  buf: u8[];
  pos: i32;
  constructor(buf: u8[]) {
    this.buf = buf;
    this.pos = 0;
  }
}

function _wN(w: _W, v: u64, n: i32): void {
  for (const i of range(0, n)) {
    w.buf.push(((v >> ((i * 8) as u64)) & 255u64) as u8);
  }
}

function _wBool(w: _W, v: bool): void {
  w.buf.push(v ? 1u8 : 0u8);
}

function _wU8(w: _W, v: u8): void {
  w.buf.push(v);
}

function _wU16(w: _W, v: u16): void {
  _wN(w, v as u64, 2);
}

function _wU32(w: _W, v: u32): void {
  _wN(w, v as u64, 4);
}

function _wU64(w: _W, v: u64): void {
  _wN(w, v, 8);
}

function _wI8(w: _W, v: i8): void {
  _wN(w, (v as u8) as u64, 1);
}

function _wI16(w: _W, v: i16): void {
  _wN(w, (v as u16) as u64, 2);
}

function _wI32(w: _W, v: i32): void {
  _wN(w, (v as u32) as u64, 4);
}

function _wI64(w: _W, v: i64): void {
  _wN(w, v as u64, 8);
}

function _wF32(w: _W, v: f32): void {
  _wN(w, bitsOfF32(v) as u64, 4);
}

function _wF64(w: _W, v: f64): void {
  _wN(w, bitsOf(v), 8);
}

function _wStr(w: _W, v: string): void {
  _wU32(w, v.byteLength as u32);
  for (const b of v.bytes()) {
    w.buf.push(b);
  }
}

function _rN(r: _R, n: i32): u64 {
  let acc: u64 = 0u64;
  for (const i of range(0, n)) {
    acc = acc | ((r.buf[r.pos + i] as u64) << ((i * 8) as u64));
  }
  r.pos = r.pos + n;
  return acc;
}

function _rBool(r: _R): bool {
  return _rN(r, 1) !== 0u64;
}

function _rU8(r: _R): u8 {
  return _rN(r, 1) as u8;
}

function _rU16(r: _R): u16 {
  return _rN(r, 2) as u16;
}

function _rU32(r: _R): u32 {
  return _rN(r, 4) as u32;
}

function _rU64(r: _R): u64 {
  return _rN(r, 8);
}

function _rI8(r: _R): i8 {
  return (_rN(r, 1) as u8) as i8;
}

function _rI16(r: _R): i16 {
  return (_rN(r, 2) as u16) as i16;
}

function _rI32(r: _R): i32 {
  return (_rN(r, 4) as u32) as i32;
}

function _rI64(r: _R): i64 {
  return _rN(r, 8) as i64;
}

function _rF32(r: _R): f32 {
  return fromBitsF32(_rN(r, 4) as u32);
}

function _rF64(r: _R): f64 {
  return fromBits(_rN(r, 8));
}

function _rStr(r: _R): string {
  const n = _rU32(r) as i32;
  const bytes: u8[] = [];
  for (const i of range(0, n)) {
    bytes.push(r.buf[r.pos + i]);
  }
  r.pos = r.pos + n;
  const s = fromUtf8(bytes);
  switch (s.kind) {
    case "ok":
      return s.value;
    case "err":
      return "";
  }
}

function _kind(status: i32): CapsuleFailKind {
  if (status === 16) {
    return CapsuleFailKind.Trap;
  }
  if (status === 17) {
    return CapsuleFailKind.OutOfFuel;
  }
  if (status === 18) {
    return CapsuleFailKind.OutOfMemory;
  }
  if (status === 19) {
    return CapsuleFailKind.TimeLimit;
  }
  if (status === 20) {
    return CapsuleFailKind.Abi;
  }
  if (status === 21) {
    return CapsuleFailKind.NotRunning;
  }
  if (status === 22) {
    return CapsuleFailKind.BadCall;
  }
  return CapsuleFailKind.Other;
}
"#;

/// Generate the OxiScript module for capsule `name` (its host interface type is `iface_ty`, module `iface_module`).
pub fn generate(wit: &Wit, iface_ty: &str, iface_module: &str) -> Result<String, BindgenError> {
    let mut g = Gen { wit, helpers: Vec::new(), enc: HashMap::new(), dec: HashMap::new(), n: 0 };
    // names the module defines: types, functions, helpers
    let mut used: Vec<String> = TAKEN.iter().map(|s| (*s).to_string()).collect();
    let mut claim = |n: &str, what: &str| -> Result<(), BindgenError> {
        if used.iter().any(|u| u == n) {
            return Err(BindgenError(format!("{what} `{n}` collides with another generated name; rename it in the WIT file")));
        }
        used.push(n.to_string());
        Ok(())
    };
    let mut out = String::from(HEADER);
    let _ = writeln!(out, "import {{ {iface_ty} }} from \"{iface_module}\";");
    out.push_str(RUNTIME);

    // the capsule's own types
    out.push('\n');
    for (tname, def) in &wit.types {
        let pn = pascal(tname);
        match def {
            TypeDef::Alias(_) => continue,
            TypeDef::Record(fs) => {
                claim(&pn, "type")?;
                let _ = writeln!(out, "export struct {pn} {{");
                for (f, ft) in fs {
                    let _ = writeln!(out, "  {}: {};", camel(f), g.oxs(ft)?);
                }
                out.push_str("}\n\n");
            }
            TypeDef::Variant(cs) => {
                claim(&pn, "type")?;
                let arms: Result<Vec<String>, BindgenError> = cs
                    .iter()
                    .map(|(c, ct)| match ct {
                        Some(ct) => Ok(format!("{{ kind: \"{}\"; value: {} }}", camel(c), g.oxs(ct)?)),
                        None => Ok(format!("{{ kind: \"{}\" }}", camel(c))),
                    })
                    .collect();
                let _ = writeln!(out, "export type {pn} = {};\n", arms?.join(" | "));
            }
            TypeDef::Enum(cs) => {
                claim(&pn, "type")?;
                let arms: Vec<String> = cs.iter().map(|c| format!("{{ kind: \"{}\" }}", camel(c))).collect();
                let _ = writeln!(out, "export type {pn} = {};\n", arms.join(" | "));
            }
        }
    }

    // the exported functions
    let mut fns = String::new();
    for (idx, f) in wit.exports.iter().enumerate() {
        let fname = camel(&f.name);
        claim(&fname, "function")?;
        let ret = match &f.result {
            Some(t) => g.oxs(t)?,
            None => "bool".into(),
        };
        let mut params = vec![format!("capsule: {iface_ty}")];
        let mut seen: Vec<String> = vec!["capsule".into()];
        let mut writes = String::new();
        for (p, t) in &f.params {
            let mut pn = camel(p);
            if pn == "capsule" {
                pn.push('_');
            }
            if seen.contains(&pn) {
                return Err(BindgenError(format!("parameter names of `{}` collide after conversion to camelCase", f.name)));
            }
            seen.push(pn.clone());
            params.push(format!("{pn}: {}", g.oxs(t)?));
            let e = g.enc_fn(t)?;
            let _ = writeln!(writes, "  {e}(_w, {pn});");
        }
        let read = match &f.result {
            Some(t) => {
                let d = g.dec_fn(t)?;
                format!("  const _r = new _R(_out);\n  return Ok({d}(_r));\n")
            }
            None => "  return Ok(true);\n".to_string(),
        };
        let _ = write!(
            fns,
            "// WIT `{}`{}\nexport function {fname}({}): Result<{ret}, CapsuleFailed> {{\n  const _w = new _W();\n{writes}  const _out = _call(capsule, {idx}, _w.buf)?;\n{read}}}\n\n",
            f.name,
            f.interface.as_ref().map_or_else(String::new, |i| format!(" (interface `{i}`)")),
            params.join(", ")
        );
    }

    for h in &g.helpers {
        out.push_str(h);
        out.push('\n');
    }
    let _ = write!(
        out,
        r#"function _failure(capsule: {iface_ty}, status: i32): CapsuleFailed {{
  const m = capsule.failure();
  let text = "";
  switch (m.kind) {{
    case "ok":
      text = m.value;
    case "err":
      text = "";
  }}
  return {{ kind: _kind(status), message: text }};
}}

function _call(capsule: {iface_ty}, func: i32, args: u8[]): Result<u8[], CapsuleFailed> {{
  const r = capsule.call(func, args);
  switch (r.kind) {{
    case "err":
      return Err(_failure(capsule, r.error));
    case "ok":
      const t = capsule.take();
      switch (t.kind) {{
        case "ok":
          return Ok(t.value);
        case "err":
          return Err(_failure(capsule, t.error));
      }}
  }}
}}

/// Build a fresh instance after a failure (new memory; nothing survives). `Err` when it cannot start.
export function capsuleRestart(capsule: {iface_ty}): Result<bool, CapsuleFailed> {{
  const r = capsule.restart();
  switch (r.kind) {{
    case "ok":
      return Ok(true);
    case "err":
      return Err(_failure(capsule, r.error));
  }}
}}

/// Is the capsule running (not stopped by an earlier failure)?
export function capsuleRunning(capsule: {iface_ty}): bool {{
  return capsule.running() === 1;
}}

/// Lines the capsule wrote through its `log` capability since the last call (empty when none or not granted).
export function capsuleLog(capsule: {iface_ty}): string {{
  const m = capsule.log_take();
  switch (m.kind) {{
    case "ok":
      return m.value;
    case "err":
      return "";
  }}
}}

"#
    );
    out.push_str(&fns);
    Ok(out.trim_end().to_string() + "\n")
}

/// What `oxi capsule bindgen` writes for one capsule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Generated {
    /// The OxiScript binding (`capsules/<name>.oxs`).
    pub oxs: String,
    /// The host interface (`idl/capsule_<name>.idl`).
    pub idl: String,
}

/// Parse the WIT source and generate both files.
pub fn files(name: &str, wit_src: &str) -> Result<Generated, String> {
    if !crate::provider::valid_name(name) {
        return Err(format!("capsule name `{name}` must be lower-case letters, digits and `_`, starting with a letter (at most 32)"));
    }
    let wit = crate::wit::parse(wit_src).map_err(|e| e.to_string())?;
    let oxs = generate(&wit, &crate::provider::type_name_for(name), &crate::provider::module_for(name)).map_err(|e| e.to_string())?;
    Ok(Generated { oxs, idl: crate::provider::idl_source(name) })
}
