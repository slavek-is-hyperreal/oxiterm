//! The host interface definition language (IDL): a small text format that
//! describes a *capability* (what a host offers a script) and compiles to plain
//! Core Wasm imports. No Component Model dependency; the format is kept simple
//! enough to be mechanically convertible to WIT later.
//!
//! ```text
//! // comment
//! interface Log "host:log" @1 {
//!     fn write(level: u8, msg: str);
//! }
//! interface State "host:state" @1 {
//!     handle Slot;
//!     fn open(key: str) -> result<Slot>;
//!     fn get_i64(slot: Slot) -> result<i64>;
//!     fn read_str(slot: Slot) -> result<str>;
//!     callback OnChange(slot: Slot);
//!     fn watch(slot: Slot, cb: OnChange);
//! }
//! ```
//!
//! Grammar (EBNF; `//` comments and whitespace are skipped):
//! ```text
//! file      = { interface } ;
//! interface = "interface" Ident String "@" Int "{" { member } "}" ;
//! member    = "handle" Ident ";"
//!           | "fn" Ident "(" [ params ] ")" [ "->" ret ] ";"
//!           | "async" "fn" Ident "(" [ params ] ")" "->" "result" "<" ( "void" | asyncty ) [ "," Ident (* a record *) ] ">" ";"
//!           | "enum" Ident "{" Ident "=" Int { "," Ident [ "=" Int ] } [ "," ] "}"
//!           | "record" Ident "{" { Ident ":" fieldty "=" source ";" } "}" ;
//! fieldty   = "i32" | "str" | "str" "?" | Ident (* an enum *) ;
//! source    = "status" | "value" | Ident (* a `fn name(id: i32) -> result<str>` of the interface *) ;
//!           | "callback" Ident "(" [ params ] ")" [ "->" prim ] ";"
//! asyncty   = "bool" | "i8" | "u8" | "i16" | "u16" | "i32" | "u32" | "str" | "bytes" | Ident (* a handle *) ;
//! params    = param { "," param } [ "," ] ;   param = Ident ":" type ;
//! type      = prim | "str" | "bytes" | Ident ;   (* Ident = a handle or callback of this interface *)
//! ret       = prim | Ident (* handle *) | "result" "<" ( "void" | type-without-callback ) ">" ;
//! prim      = "bool" | "i8" | "u8" | "i16" | "u16" | "i32" | "u32" | "i64" | "u64" | "f32" | "f64" ;
//! ```
//!
//! # Typed errors of an `async fn` (stage 8.4, G2)
//!
//! `async fn start_supervised(..) -> result<i32, IsolateFailed>;` gives the awaited member the program
//! type `Result<i32, IsolateFailed>` instead of `Result<i32, i32>`. `IsolateFailed` is a `record` of the
//! interface (importable like a handle: `import { IsolateFailed } from "host:iso"`); an `enum` of the
//! interface is the type of a record field. The ABI of the start and completion is unchanged (`Done(op,
//! status, value)`): the **lowering** builds the record when `status != 0`, field by field, from its
//! `source`: `status` (the status, an enum field; a status that is not a named member of the enum
//! becomes the LAST member, the catch-all, and then no pull is made), `value` (the completion's `value`,
//! an `i32` field) or the name of a function of the interface `fn f(id: i32) -> result<str>` that is
//! called with the completion's `value` (a `str` field gets `""` when the call fails, a `str?` field
//! gets `null`). So a record crosses the boundary as a few ordinary scalars and out-buffer strings, no
//! new wire format.
//!
//! # Mapping to Wasm imports
//!
//! Import module = `"<module>@<version>"` (e.g. `host:log@1`), import name =
//! the function name. Every function takes the instance's capability handle
//! as an implicit first `i32` (`self`): a script can only call what it was
//! handed, and the host validates the handle on every call.
//!
//! | IDL type | Wasm params |
//! |---|---|
//! | `bool`, `i8..i32`, `u8..u32` | one `i32` (canonical sign/zero extension) |
//! | `i64`, `u64` | `i64` |
//! | `f32`, `f64` | `f32`, `f64` |
//! | `str`, `bytes` | `(ptr: i32, len: i32)`, borrowed for the call: UTF-8 bytes (`str`) resp. raw bytes in guest memory |
//! | handle `H` | `i32` host-managed opaque id (generational; the host validates) |
//! | callback `C` | `i32` closure pointer, ownership transferred to the host |
//!
//! Results: `-> T` (prim/handle) = `[T]`; none = `[]`; `result<void>` =
//! `[i32 status]`; `result<T>` = `[i32 status, T]` (Core Wasm multi-value);
//! `result<str|bytes>` = `[i32 status, i32 len]` and two extra trailing params
//! `(out_ptr: i32, out_cap: i32)`: the host writes at most `out_cap` bytes
//! into guest memory and returns the full length; if `len > out_cap` it
//! returns `STATUS_BUFFER_TOO_SMALL` with the needed `len`, **without
//! side effects**, and the guest retries with a bigger buffer. (The host may
//! not call into the guest: see `exports` re-entrancy rule.) Status `0` is
//! success; the value result of a failed call is zero.
//!
//! # `async fn` (stage 8.4a step A4, spec AS-23 .. AS-26)
//!
//! `async fn name(params) -> result<T>;` is declaration sugar, expanded by [`parse`] into plain members
//! (so the Wasm imports, the callback exports and every host stay as they are):
//!
//! ```text
//! handle Op;                                            // once per interface (unless declared)
//! callback Done(op: Op, status: i32, value: i32);       // once per interface (unless declared)
//! fn name_begin(params, cb: Done) -> result<Op>;
//! fn op_cancel(op: Op) -> result<void>;                 // once per interface
//! fn name_take(op: Op) -> result<T>;                    // only when T is `str` or `bytes`
//! ```
//!
//! `T` is a scalar (`bool`, an integer of at most 32 bits, a handle) delivered in `value`, `void`
//! (`value` is 0), or `str`/`bytes`, pulled with `name_take` after the completion (the length is
//! `value`). The expansion is recorded in [`Interface::asyncs`]: the checker shows each as the
//! `async` member `name_async` and hides the generated members. The completion fires exactly once,
//! or never after a successful `op_cancel`; cancelling a finished operation is not an error and
//! releases its unread result (`name_take` is repeatable until then, because the out-buffer protocol
//! may call it twice). Adding `async fn` members to a shipped interface is additive: the version
//! stays (`host:net@1`), an older host refuses the new imports with `OXS-E0401`.
//!
//! Callbacks (`callback C(...)`): the module exports `cb:<Interface>.<C>`
//! with signature `(closure: i32, params...) -> ret`; `str`/`bytes` params
//! arrive as `(ptr, len)` into the scratch region written by the host.

use crate::layout::Prim;
use crate::WasmTy;
use std::fmt;

/// Example interface: the `log` capability (also a test fixture).
pub const EXAMPLE_LOG_IDL: &str = include_str!("../idl/log.idl");
/// Example interface: the `state` capability (also a test fixture).
pub const EXAMPLE_STATE_IDL: &str = include_str!("../idl/state.idl");
/// Built-in OxiUI capability interface (`host:ui@1`).
pub const UI_IDL: &str = include_str!("../idl/ui.idl");
/// Built-in OxiUI capability interface (`host:storage@1`): per-app key/value strings.
pub const STORAGE_IDL: &str = include_str!("../idl/storage.idl");
/// Built-in OxiUI capability interface (`host:http@1`): allowlisted HTTPS requests.
pub const HTTP_IDL: &str = include_str!("../idl/http.idl");
/// Built-in capability interface (`host:canvas@1`): immediate-mode 2D drawing (stage 8.Draw).
pub const CANVAS_IDL: &str = include_str!("../idl/canvas.idl");
/// Native-embedder capability interface (`host:clock@1`): wall clock and monotonic stopwatch (stage 8.IO).
pub const CLOCK_IDL: &str = include_str!("../idl/clock.idl");
/// Native-embedder capability interface (`host:fs@1`): files inside operator-granted directories (stage 8.IO).
pub const FS_IDL: &str = include_str!("../idl/fs.idl");
/// Native-embedder capability interface (`host:proc@1`): run operator-allowed programs (stage 8.IO slice 2).
pub const PROC_IDL: &str = include_str!("../idl/proc.idl");
/// Native-embedder capability interface (`host:net@1`): TCP to and from operator-granted addresses (stage 8.IO slice 2).
pub const NET_IDL: &str = include_str!("../idl/net.idl");
/// Async awaitable timer capability interface (`host:timer@1`): sleep with cancellation (stage 8.4a step A1).
pub const TIMER_IDL: &str = include_str!("../idl/timer.idl");
/// Channel sending end (`host:tx@1`, stage 8.4): copied blocks, backpressure, `try_send`.
pub const TX_IDL: &str = include_str!("../idl/tx.idl");
/// Channel receiving end (`host:rx@1`, stage 8.4).
pub const RX_IDL: &str = include_str!("../idl/rx.idl");
/// Isolates and channels (`host:iso@1`, stage 8.4).
pub const ISO_IDL: &str = include_str!("../idl/iso.idl");

/// Host call succeeded.
pub const STATUS_OK: i32 = 0;
/// `result<str|bytes>`: output buffer too small; `len` holds the needed size.
pub const STATUS_BUFFER_TOO_SMALL: i32 = 1;
/// Capability or handle invalid, revoked or not granted.
pub const STATUS_DENIED: i32 = 2;
/// First status code a host may define for its own errors.
pub const STATUS_HOST_ERROR_BASE: i32 = 16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdlTy {
    Prim(Prim),
    Str,
    Bytes,
    /// A handle type declared in the same interface.
    Handle(String),
    /// A callback type declared in the same interface (parameters only).
    Callback(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdlRet {
    Void,
    /// Direct value: a primitive or a handle.
    Value(IdlTy),
    /// `result<void>` is `Result(None)`.
    Result(Option<IdlTy>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdlParam {
    pub name: String,
    pub ty: IdlTy,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdlFn {
    pub name: String,
    pub params: Vec<IdlParam>,
    pub ret: IdlRet,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdlCallback {
    pub name: String,
    pub params: Vec<IdlParam>,
    /// `None` = void.
    pub ret: Option<Prim>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interface {
    /// The type name scripts see (`import { Log } from "host:log"`).
    pub name: String,
    /// Wasm import namespace without version, `host:<name>`.
    pub module: String,
    pub version: u32,
    pub handles: Vec<String>,
    pub fns: Vec<IdlFn>,
    pub callbacks: Vec<IdlCallback>,
    /// The `async fn` members, already expanded into `fns` / `handles` / `callbacks` (A4).
    pub asyncs: Vec<IdlAsync>,
    /// `enum` declarations (G2): types of record fields.
    pub enums: Vec<IdlEnum>,
    /// `record` declarations (G2): typed errors of `async fn` members.
    pub records: Vec<IdlRecord>,
}

/// An `enum` of an interface: `i32` values; the last member is the catch-all of a `status` field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdlEnum {
    pub name: String,
    pub members: Vec<(String, i32)>,
}

/// The type of a [`IdlRecordField`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdlFieldTy {
    I32,
    /// An `enum` of the interface.
    Enum(String),
    Str,
    /// `str?`: `null` when the pull fails.
    OptStr,
}

/// Where the lowering takes a record field from (see the module docs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdlSource {
    Status,
    Value,
    /// A function of the interface, `fn name(id: i32) -> result<str>`.
    Pull(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdlRecordField {
    pub name: String,
    pub ty: IdlFieldTy,
    pub source: IdlSource,
}

/// A `record` of an interface: the typed error of an `async fn`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdlRecord {
    pub name: String,
    pub fields: Vec<IdlRecordField>,
}

/// One `async fn name(params) -> result<T>;` of an interface (stage 8.4a step A4).
///
/// The program sees it as the `async` member `name_async(params) -> Result<T, i32>`; at the ABI it is
/// [`IdlAsync::begin`] (a function of the interface taking the parameters and the `Done` callback),
/// the interface's `op_cancel` and, for a `str`/`bytes` result, [`IdlAsync::take`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdlAsync {
    /// The name as written in the IDL (`recv`); the program calls `recv_async`.
    pub name: String,
    /// The parameters of the program-visible member (without the callback).
    pub params: Vec<IdlParam>,
    /// Always an [`IdlRet::Result`].
    pub ret: IdlRet,
    /// `<name>_begin`.
    pub begin: String,
    /// `<name>_take`, for a `str`/`bytes` result.
    pub take: Option<String>,
    /// The `record` of the interface that is the error type (`result<T, Rec>`); `None` = `i32` status.
    pub error: Option<String>,
}

/// Name of the operation handle type every `async fn` interface has.
pub const ASYNC_OP_HANDLE: &str = "Op";
/// Name of the completion callback every `async fn` interface has.
pub const ASYNC_DONE_CALLBACK: &str = "Done";
/// Name of the cancel function every `async fn` interface has.
pub const ASYNC_CANCEL_FN: &str = "op_cancel";

impl IdlAsync {
    /// The name the program uses: `<name>_async`.
    pub fn member_name(&self) -> String {
        format!("{}_async", self.name)
    }
}

impl Interface {
    /// The `async fn` whose expansion contains the function `name` (`recv_begin`, `recv_take`)
    /// or whose program-visible name is `name` (`recv_async`).
    pub fn async_of(&self, name: &str) -> Option<&IdlAsync> {
        self.asyncs.iter().find(|a| a.begin == name || a.take.as_deref() == Some(name) || a.member_name() == name)
    }

    /// Whether `name` is a member the expansion of an `async fn` generated (`*_begin`, `*_take`,
    /// `op_cancel`): the program never writes these names.
    pub fn is_generated_async_member(&self, name: &str) -> bool {
        !self.asyncs.is_empty() && (name == ASYNC_CANCEL_FN || self.asyncs.iter().any(|a| a.begin == name || a.take.as_deref() == Some(name)))
    }
}

/// A plain Wasm import produced from an IDL function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WasmImport {
    /// `host:log@1`
    pub module: String,
    pub name: String,
    pub params: Vec<WasmTy>,
    pub results: Vec<WasmTy>,
}

/// A callback trampoline export produced from an IDL callback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WasmCallbackExport {
    pub name: String,
    pub params: Vec<WasmTy>,
    pub results: Vec<WasmTy>,
}

impl Interface {
    /// `host:log@1`
    pub fn import_module(&self) -> String {
        format!("{}@{}", self.module, self.version)
    }

    pub fn wasm_imports(&self) -> Vec<WasmImport> {
        self.fns
            .iter()
            .map(|f| {
                let (params, results) = flatten_fn(f);
                WasmImport {
                    module: self.import_module(),
                    name: f.name.clone(),
                    params,
                    results,
                }
            })
            .collect()
    }

    pub fn wasm_callback_exports(&self) -> Vec<WasmCallbackExport> {
        self.callbacks
            .iter()
            .map(|c| {
                let mut params = vec![WasmTy::I32];
                for p in &c.params {
                    flatten_ty(&p.ty, &mut params);
                }
                WasmCallbackExport {
                    name: crate::exports::callback_export_name(
                        &self.module,
                        self.version,
                        &self.name,
                        &c.name,
                    ),
                    params,
                    results: c.ret.iter().map(|p| p.wasm()).collect(),
                }
            })
            .collect()
    }

    pub fn find_fn(&self, name: &str) -> Option<&IdlFn> {
        self.fns.iter().find(|f| f.name == name)
    }
}

fn flatten_ty(t: &IdlTy, out: &mut Vec<WasmTy>) {
    match t {
        IdlTy::Prim(p) => out.push(p.wasm()),
        IdlTy::Str | IdlTy::Bytes => {
            out.push(WasmTy::I32);
            out.push(WasmTy::I32);
        }
        IdlTy::Handle(_) | IdlTy::Callback(_) => out.push(WasmTy::I32),
    }
}

fn flatten_fn(f: &IdlFn) -> (Vec<WasmTy>, Vec<WasmTy>) {
    let mut params = vec![WasmTy::I32]; // implicit capability handle
    for p in &f.params {
        flatten_ty(&p.ty, &mut params);
    }
    let results = match &f.ret {
        IdlRet::Void => vec![],
        IdlRet::Value(t) => {
            let mut v = vec![];
            flatten_ty(t, &mut v);
            v
        }
        IdlRet::Result(None) => vec![WasmTy::I32],
        IdlRet::Result(Some(IdlTy::Str | IdlTy::Bytes)) => {
            params.push(WasmTy::I32); // out_ptr
            params.push(WasmTy::I32); // out_cap
            vec![WasmTy::I32, WasmTy::I32]
        }
        IdlRet::Result(Some(t)) => {
            let mut v = vec![WasmTy::I32];
            flatten_ty(t, &mut v);
            v
        }
    };
    (params, results)
}

// ---- errors -------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdlError {
    pub line: u32,
    pub col: u32,
    pub msg: String,
}

impl fmt::Display for IdlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "idl:{}:{}: {}", self.line, self.col, self.msg)
    }
}

impl std::error::Error for IdlError {}

// ---- lexer --------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tok {
    Ident(String),
    Int(u64),
    Str(String),
    Sym(&'static str),
    Eof,
}

struct Lexed {
    tok: Tok,
    line: u32,
    col: u32,
}

fn lex(src: &str) -> Result<Vec<Lexed>, IdlError> {
    let mut out = Vec::new();
    let chars: Vec<char> = src.chars().collect();
    let (mut i, mut line, mut col) = (0usize, 1u32, 1u32);
    let err = |line, col, msg: &str| IdlError {
        line,
        col,
        msg: msg.to_string(),
    };
    while i < chars.len() {
        let c = chars[i];
        let (sl, sc) = (line, col);
        let adv = |i: &mut usize, line: &mut u32, col: &mut u32, c: char| {
            *i += 1;
            if c == '\n' {
                *line += 1;
                *col = 1;
            } else {
                *col += 1;
            }
        };
        if c.is_whitespace() {
            adv(&mut i, &mut line, &mut col, c);
        } else if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                let ch = chars[i];
                adv(&mut i, &mut line, &mut col, ch);
            }
        } else if c.is_ascii_alphabetic() || c == '_' {
            let mut s = String::new();
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                s.push(chars[i]);
                let ch = chars[i];
                adv(&mut i, &mut line, &mut col, ch);
            }
            out.push(Lexed {
                tok: Tok::Ident(s),
                line: sl,
                col: sc,
            });
        } else if c.is_ascii_digit() {
            let mut n: u64 = 0;
            while i < chars.len() && chars[i].is_ascii_digit() {
                n = n
                    .checked_mul(10)
                    .and_then(|n| n.checked_add(chars[i] as u64 - '0' as u64))
                    .ok_or_else(|| err(sl, sc, "integer too large"))?;
                let ch = chars[i];
                adv(&mut i, &mut line, &mut col, ch);
            }
            out.push(Lexed {
                tok: Tok::Int(n),
                line: sl,
                col: sc,
            });
        } else if c == '"' {
            adv(&mut i, &mut line, &mut col, c);
            let mut s = String::new();
            loop {
                match chars.get(i) {
                    None | Some('\n') => return Err(err(sl, sc, "unterminated string")),
                    Some('"') => {
                        adv(&mut i, &mut line, &mut col, '"');
                        break;
                    }
                    Some(&ch) => {
                        s.push(ch);
                        adv(&mut i, &mut line, &mut col, ch);
                    }
                }
            }
            out.push(Lexed {
                tok: Tok::Str(s),
                line: sl,
                col: sc,
            });
        } else if c == '-' && chars.get(i + 1) == Some(&'>') {
            adv(&mut i, &mut line, &mut col, '-');
            adv(&mut i, &mut line, &mut col, '>');
            out.push(Lexed {
                tok: Tok::Sym("->"),
                line: sl,
                col: sc,
            });
        } else {
            let sym = match c {
                '{' => "{",
                '}' => "}",
                '(' => "(",
                ')' => ")",
                ';' => ";",
                ':' => ":",
                ',' => ",",
                '@' => "@",
                '<' => "<",
                '>' => ">",
                '?' => "?",
                '=' => "=",
                _ => return Err(err(sl, sc, &format!("unexpected character `{c}`"))),
            };
            adv(&mut i, &mut line, &mut col, c);
            out.push(Lexed {
                tok: Tok::Sym(sym),
                line: sl,
                col: sc,
            });
        }
    }
    out.push(Lexed {
        tok: Tok::Eof,
        line,
        col,
    });
    Ok(out)
}

// ---- parser -------------------------------------------------------------

fn prim_of(name: &str) -> Option<Prim> {
    Some(match name {
        "bool" => Prim::Bool,
        "i8" => Prim::I8,
        "u8" => Prim::U8,
        "i16" => Prim::I16,
        "u16" => Prim::U16,
        "i32" => Prim::I32,
        "u32" => Prim::U32,
        "i64" => Prim::I64,
        "u64" => Prim::U64,
        "f32" => Prim::F32,
        "f64" => Prim::F64,
        _ => return None,
    })
}

struct P {
    toks: Vec<Lexed>,
    pos: usize,
}

impl P {
    fn peek(&self) -> &Tok {
        &self.toks[self.pos].tok
    }
    fn err<T>(&self, msg: impl Into<String>) -> Result<T, IdlError> {
        let l = &self.toks[self.pos];
        Err(IdlError {
            line: l.line,
            col: l.col,
            msg: msg.into(),
        })
    }
    fn bump(&mut self) -> Tok {
        let t = self.toks[self.pos].tok.clone();
        if self.pos + 1 < self.toks.len() {
            self.pos += 1;
        }
        t
    }
    fn sym(&mut self, s: &'static str) -> Result<(), IdlError> {
        if *self.peek() == Tok::Sym(s) {
            self.bump();
            Ok(())
        } else {
            self.err(format!("expected `{s}`, found {}", show(self.peek())))
        }
    }
    fn eat_sym(&mut self, s: &'static str) -> bool {
        if *self.peek() == Tok::Sym(s) {
            self.bump();
            true
        } else {
            false
        }
    }
    fn ident(&mut self) -> Result<String, IdlError> {
        match self.peek().clone() {
            Tok::Ident(s) => {
                self.bump();
                Ok(s)
            }
            t => self.err(format!("expected an identifier, found {}", show(&t))),
        }
    }
    fn kw(&mut self, k: &str) -> Result<(), IdlError> {
        match self.peek() {
            Tok::Ident(s) if s == k => {
                self.bump();
                Ok(())
            }
            t => self.err(format!("expected `{k}`, found {}", show(t))),
        }
    }
}

fn show(t: &Tok) -> String {
    match t {
        Tok::Ident(s) => format!("`{s}`"),
        Tok::Int(n) => format!("`{n}`"),
        Tok::Str(s) => format!("\"{s}\""),
        Tok::Sym(s) => format!("`{s}`"),
        Tok::Eof => "end of file".into(),
    }
}

/// Parse an IDL file into interfaces, then validate it.
pub fn parse(src: &str) -> Result<Vec<Interface>, IdlError> {
    let mut p = P {
        toks: lex(src)?,
        pos: 0,
    };
    let mut out = Vec::new();
    while *p.peek() != Tok::Eof {
        out.push(parse_interface(&mut p)?);
    }
    for i in &out {
        validate(i).map_err(|msg| IdlError {
            line: 0,
            col: 0,
            msg,
        })?;
    }
    let mut seen = std::collections::HashSet::new();
    for i in &out {
        if !seen.insert((i.module.clone(), i.version)) {
            return Err(IdlError {
                line: 0,
                col: 0,
                msg: format!("duplicate module {}@{}", i.module, i.version),
            });
        }
    }
    Ok(out)
}

fn parse_interface(p: &mut P) -> Result<Interface, IdlError> {
    p.kw("interface")?;
    let name = p.ident()?;
    let module = match p.bump() {
        Tok::Str(s) => s,
        t => {
            return p.err(format!(
                "expected the module name string, found {}",
                show(&t)
            ))
        }
    };
    if !module.starts_with(crate::exports::HOST_NAMESPACE_PREFIX)
        || module.len() <= 5
        || module.contains('@')
    {
        return p.err(format!(
            "module name `{module}` must look like `host:<name>` (no version)"
        ));
    }
    p.sym("@")?;
    let version = match p.bump() {
        Tok::Int(n) if n >= 1 => match u32::try_from(n) {
            Ok(v) => v,
            Err(_) => return p.err("version too large"),
        },
        t => {
            return p.err(format!(
                "expected a version number >= 1, found {}",
                show(&t)
            ))
        }
    };
    p.sym("{")?;
    let mut itf = Interface {
        name,
        module,
        version,
        handles: vec![],
        fns: vec![],
        callbacks: vec![],
        asyncs: vec![],
        enums: vec![],
        records: vec![],
    };
    // `async fn` members are collected and expanded after the whole body is read, so `handle Op;` and
    // `callback Done(..)` may be written explicitly before or after them
    let mut raw_asyncs: Vec<RawAsync> = Vec::new();
    while !p.eat_sym("}") {
        match p.peek().clone() {
            Tok::Ident(k) if k == "async" => {
                p.bump();
                let (line, col) = (p.toks[p.pos].line, p.toks[p.pos].col);
                p.kw("fn")?;
                let name = p.ident()?;
                let params = parse_params(p, &itf)?;
                if !p.eat_sym("->") {
                    return p.err("an `async fn` must return `result<T>` or `result<void>`");
                }
                let (ret, error) = parse_ret_err(p, &itf, true)?;
                p.sym(";")?;
                raw_asyncs.push((name, params, ret, line, col, error));
            }
            Tok::Ident(k) if k == "handle" => {
                p.bump();
                itf.handles.push(p.ident()?);
                p.sym(";")?;
            }
            Tok::Ident(k) if k == "enum" => {
                p.bump();
                let e = parse_enum(p)?;
                itf.enums.push(e);
            }
            Tok::Ident(k) if k == "record" => {
                p.bump();
                let r = parse_record(p, &itf)?;
                itf.records.push(r);
            }
            Tok::Ident(k) if k == "fn" => {
                p.bump();
                let name = p.ident()?;
                let params = parse_params(p, &itf)?;
                let ret = if p.eat_sym("->") {
                    parse_ret_err(p, &itf, false)?.0
                } else {
                    IdlRet::Void
                };
                p.sym(";")?;
                itf.fns.push(IdlFn { name, params, ret });
            }
            Tok::Ident(k) if k == "callback" => {
                p.bump();
                let name = p.ident()?;
                let params = parse_params(p, &itf)?;
                let ret = if p.eat_sym("->") {
                    let id = p.ident()?;
                    match prim_of(&id) {
                        Some(pr) => Some(pr),
                        None => return p.err("callback results must be a primitive"),
                    }
                } else {
                    None
                };
                p.sym(";")?;
                itf.callbacks.push(IdlCallback { name, params, ret });
            }
            t => {
                return p.err(format!(
                    "expected `handle`, `fn`, `async fn`, `callback`, `enum`, `record` or `}}`, found {}",
                    show(&t)
                ))
            }
        }
    }
    expand_asyncs(&mut itf, raw_asyncs)?;
    Ok(itf)
}

/// Expands the `async fn` members of `itf` (AS-23): `Op`, `Done`, `op_cancel` once, then `<name>_begin`
/// and, for a `str`/`bytes` result, `<name>_take`, in declaration order.
type RawAsync = (String, Vec<IdlParam>, IdlRet, u32, u32, Option<String>);

fn expand_asyncs(itf: &mut Interface, raw: Vec<RawAsync>) -> Result<(), IdlError> {
    if raw.is_empty() {
        return Ok(());
    }
    let at = |line: u32, col: u32, msg: String| IdlError { line, col, msg };
    let (line0, col0) = (raw[0].3, raw[0].4);
    let op = IdlTy::Handle(ASYNC_OP_HANDLE.to_string());
    let done_params = vec![
        IdlParam { name: "op".into(), ty: op.clone() },
        IdlParam { name: "status".into(), ty: IdlTy::Prim(Prim::I32) },
        IdlParam { name: "value".into(), ty: IdlTy::Prim(Prim::I32) },
    ];
    if !itf.handles.iter().any(|h| h == ASYNC_OP_HANDLE) {
        itf.handles.push(ASYNC_OP_HANDLE.to_string());
    }
    match itf.callbacks.iter().find(|c| c.name == ASYNC_DONE_CALLBACK) {
        None => itf.callbacks.push(IdlCallback { name: ASYNC_DONE_CALLBACK.into(), params: done_params.clone(), ret: None }),
        Some(c) if c.params == done_params && c.ret.is_none() => {}
        Some(_) => {
            return Err(at(line0, col0, format!("interface {}: `callback Done` must be `Done(op: Op, status: i32, value: i32)` to be used by `async fn`", itf.name)));
        }
    }
    for (name, params, ret, line, col, error) in raw {
        let value_ok = |t: &IdlTy| match t {
            IdlTy::Prim(p) => matches!(p, Prim::Bool | Prim::I8 | Prim::U8 | Prim::I16 | Prim::U16 | Prim::I32 | Prim::U32),
            IdlTy::Handle(h) => h != ASYNC_OP_HANDLE,
            IdlTy::Str | IdlTy::Bytes => true,
            IdlTy::Callback(_) => false,
        };
        match &ret {
            IdlRet::Result(None) => {}
            IdlRet::Result(Some(t)) if value_ok(t) => {}
            _ => {
                return Err(at(line, col, format!("`async fn {name}`: the result must be `result<void>`, or `result<T>` with `T` a bool, an integer of at most 32 bits, a handle, `str` or `bytes` (the completion carries one `i32`)")));
            }
        }
        if params.iter().any(|p| p.name == "cb") {
            return Err(at(line, col, format!("`async fn {name}`: the parameter name `cb` is reserved for the completion callback")));
        }
        if params.iter().any(|p| matches!(p.ty, IdlTy::Callback(_))) {
            return Err(at(line, col, format!("`async fn {name}` cannot take a callback parameter")));
        }
        let begin = format!("{name}_begin");
        let take = matches!(&ret, IdlRet::Result(Some(IdlTy::Str | IdlTy::Bytes))).then(|| format!("{name}_take"));
        for g in std::iter::once(&begin).chain(take.iter()) {
            if itf.fns.iter().any(|f| f.name == *g) || itf.handles.contains(g) || itf.callbacks.iter().any(|c| c.name == *g) {
                return Err(at(line, col, format!("`async fn {name}` expands to `{g}`, which the interface declares itself")));
            }
        }
        if itf.asyncs.iter().any(|a| a.name == name) || itf.fns.iter().any(|f| f.name == format!("{name}_async")) {
            return Err(at(line, col, format!("`async fn {name}`: the name `{name}_async` is already taken")));
        }
        let mut bp = params.clone();
        bp.push(IdlParam { name: "cb".into(), ty: IdlTy::Callback(ASYNC_DONE_CALLBACK.into()) });
        itf.fns.push(IdlFn { name: begin.clone(), params: bp, ret: IdlRet::Result(Some(op.clone())) });
        if let (Some(t), IdlRet::Result(Some(rt))) = (&take, &ret) {
            itf.fns.push(IdlFn {
                name: t.clone(),
                params: vec![IdlParam { name: "op".into(), ty: op.clone() }],
                ret: IdlRet::Result(Some(rt.clone())),
            });
        }
        itf.asyncs.push(IdlAsync { name, params, ret, begin, take, error });
    }
    let cancel = IdlFn {
        name: ASYNC_CANCEL_FN.into(),
        params: vec![IdlParam { name: "op".into(), ty: op.clone() }],
        ret: IdlRet::Result(None),
    };
    match itf.fns.iter().find(|f| f.name == ASYNC_CANCEL_FN) {
        None => itf.fns.push(cancel),
        Some(f) if *f == cancel => {}
        Some(_) => {
            return Err(at(line0, col0, format!("interface {}: `fn op_cancel` must be `op_cancel(op: Op) -> result<void>` to be used by `async fn`", itf.name)));
        }
    }
    Ok(())
}

fn parse_params(p: &mut P, itf: &Interface) -> Result<Vec<IdlParam>, IdlError> {
    p.sym("(")?;
    let mut out = Vec::new();
    while !p.eat_sym(")") {
        let name = p.ident()?;
        p.sym(":")?;
        let ty = parse_ty(p, itf)?;
        out.push(IdlParam { name, ty });
        if !p.eat_sym(",") {
            p.sym(")")?;
            break;
        }
    }
    Ok(out)
}

fn parse_ty(p: &mut P, itf: &Interface) -> Result<IdlTy, IdlError> {
    let id = p.ident()?;
    if let Some(pr) = prim_of(&id) {
        return Ok(IdlTy::Prim(pr));
    }
    match id.as_str() {
        "str" => Ok(IdlTy::Str),
        "bytes" => Ok(IdlTy::Bytes),
        _ => {
            if itf.handles.contains(&id) {
                Ok(IdlTy::Handle(id))
            } else if itf.callbacks.iter().any(|c| c.name == id) {
                Ok(IdlTy::Callback(id))
            } else {
                p.err(format!(
                    "unknown type `{id}` (handles and callbacks must be declared before use)"
                ))
            }
        }
    }
}

/// `result<T>` / `T` as a return type; with `allow_error` also `result<T, Record>`.
fn parse_ret_err(p: &mut P, itf: &Interface, allow_error: bool) -> Result<(IdlRet, Option<String>), IdlError> {
    if matches!(p.peek(), Tok::Ident(s) if s == "result") {
        p.bump();
        p.sym("<")?;
        let r = if matches!(p.peek(), Tok::Ident(s) if s == "void") {
            p.bump();
            IdlRet::Result(None)
        } else {
            let t = parse_ty(p, itf)?;
            if matches!(t, IdlTy::Callback(_)) {
                return p.err("a function cannot return a callback");
            }
            IdlRet::Result(Some(t))
        };
        let mut error = None;
        if matches!(p.peek(), Tok::Sym(",")) {
            if !allow_error {
                return p.err("only an `async fn` can name an error record: `result<T, Record>`");
            }
            p.bump();
            let name = p.ident()?;
            if !itf.records.iter().any(|r| r.name == name) {
                return p.err(format!("unknown record `{name}` (records must be declared before use)"));
            }
            error = Some(name);
        }
        p.sym(">")?;
        return Ok((r, error));
    }
    let t = parse_ty(p, itf)?;
    match t {
        IdlTy::Str | IdlTy::Bytes => p.err("`str`/`bytes` results must be written `result<str>`/`result<bytes>` (they use an out buffer)"),
        IdlTy::Callback(_) => p.err("a function cannot return a callback"),
        t => Ok((IdlRet::Value(t), None)),
    }
}

fn parse_enum(p: &mut P) -> Result<IdlEnum, IdlError> {
    let name = p.ident()?;
    p.sym("{")?;
    let mut members: Vec<(String, i32)> = Vec::new();
    let mut next: i64 = 0;
    while !p.eat_sym("}") {
        let m = p.ident()?;
        if p.eat_sym("=") {
            match p.bump() {
                Tok::Int(n) if i32::try_from(n).is_ok() => next = i64::from(i32::try_from(n).unwrap_or(0)),
                t => return p.err(format!("expected an enum value (0 to 2147483647), found {}", show(&t))),
            }
        }
        if next > i64::from(i32::MAX) {
            return p.err(format!("enum {name}: the value of `{m}` is above 2147483647"));
        }
        if members.iter().any(|(n, v)| *n == m || i64::from(*v) == next) {
            return p.err(format!("enum {name}: the member `{m}` or its value {next} is already used"));
        }
        members.push((m, next as i32));
        next += 1;
        if !p.eat_sym(",") {
            p.sym("}")?;
            break;
        }
    }
    if members.len() < 2 {
        return p.err(format!("enum {name} needs at least two members (the last one is the catch-all)"));
    }
    Ok(IdlEnum { name, members })
}

fn parse_record(p: &mut P, itf: &Interface) -> Result<IdlRecord, IdlError> {
    let name = p.ident()?;
    p.sym("{")?;
    let mut fields: Vec<IdlRecordField> = Vec::new();
    while !p.eat_sym("}") {
        let fname = p.ident()?;
        p.sym(":")?;
        let tn = p.ident()?;
        let ty = match tn.as_str() {
            "i32" => IdlFieldTy::I32,
            "str" if p.eat_sym("?") => IdlFieldTy::OptStr,
            "str" => IdlFieldTy::Str,
            e if itf.enums.iter().any(|x| x.name == e) => IdlFieldTy::Enum(tn.clone()),
            _ => return p.err(format!("record {name}: the type of `{fname}` must be `i32`, `str`, `str?` or an enum declared before the record, found `{tn}`")),
        };
        p.sym("=")?;
        let src = p.ident()?;
        let source = match src.as_str() {
            "status" => IdlSource::Status,
            "value" => IdlSource::Value,
            _ => IdlSource::Pull(src),
        };
        p.sym(";")?;
        if fields.iter().any(|f| f.name == fname) {
            return p.err(format!("record {name}: duplicate field `{fname}`"));
        }
        fields.push(IdlRecordField { name: fname, ty, source });
    }
    Ok(IdlRecord { name, fields })
}

/// The rules of `enum` / `record` declarations (G2): see the module docs.
fn validate_records(i: &Interface) -> Result<(), String> {
    let mut names = std::collections::HashSet::new();
    for n in i.handles.iter().chain(i.enums.iter().map(|e| &e.name)).chain(i.records.iter().map(|r| &r.name)) {
        if !names.insert(n.as_str()) {
            return Err(format!("duplicate type name `{n}` in interface {}", i.name));
        }
    }
    for r in &i.records {
        let bad = |m: String| Err(format!("record {}.{}: {m}", i.name, r.name));
        let statuses = r.fields.iter().filter(|f| f.source == IdlSource::Status).count();
        if statuses != 1 {
            return bad(format!("exactly one field must have the source `status` (it has {statuses})"));
        }
        if r.fields.iter().filter(|f| f.source == IdlSource::Value).count() > 1 {
            return bad("at most one field can have the source `value`".into());
        }
        for f in &r.fields {
            match (&f.source, &f.ty) {
                (IdlSource::Status, IdlFieldTy::Enum(_)) | (IdlSource::Value, IdlFieldTy::I32) => {}
                (IdlSource::Status, _) => return bad(format!("`{}` has the source `status`, so its type must be an enum", f.name)),
                (IdlSource::Value, _) => return bad(format!("`{}` has the source `value`, so its type must be `i32`", f.name)),
                (IdlSource::Pull(fname), IdlFieldTy::Str | IdlFieldTy::OptStr) => {
                    let ok = i.fns.iter().find(|g| g.name == *fname).is_some_and(|g| {
                        g.params.len() == 1 && g.params[0].ty == IdlTy::Prim(Prim::I32) && g.ret == IdlRet::Result(Some(IdlTy::Str))
                    });
                    if !ok {
                        return bad(format!("`{}` is pulled with `{fname}`, which must be declared as `fn {fname}(id: i32) -> result<str>`", f.name));
                    }
                }
                (IdlSource::Pull(_), _) => return bad(format!("`{}` is pulled by a function, so its type must be `str` or `str?`", f.name)),
            }
        }
    }
    Ok(())
}

fn validate(i: &Interface) -> Result<(), String> {
    let mut names = std::collections::HashSet::new();
    for n in i
        .handles
        .iter()
        .map(String::as_str)
        .chain(i.fns.iter().map(|f| f.name.as_str()))
        .chain(i.callbacks.iter().map(|c| c.name.as_str()))
    {
        if !names.insert(n) {
            return Err(format!("duplicate name `{n}` in interface {}", i.name));
        }
    }
    for n in i.handles.iter().chain(i.callbacks.iter().map(|c| &c.name)) {
        if prim_of(n).is_some()
            || matches!(
                n.as_str(),
                "str" | "bytes" | "result" | "void" | "fn" | "handle" | "callback" | "interface"
            )
        {
            return Err(format!(
                "`{n}` is a reserved IDL word and cannot name a handle or callback"
            ));
        }
    }
    let params_of = i
        .fns
        .iter()
        .map(|f| (f.name.as_str(), &f.params))
        .chain(i.callbacks.iter().map(|c| (c.name.as_str(), &c.params)));
    for (fname, params) in params_of {
        let mut ps = std::collections::HashSet::new();
        for p in params {
            if !ps.insert(&p.name) {
                return Err(format!(
                    "duplicate parameter `{}` in {}.{}",
                    p.name, i.name, fname
                ));
            }
        }
    }
    validate_records(i)?;
    // Host to guest data arrives through the single scratch region, so a
    // callback has at most one str/bytes parameter (at most HOST_PAYLOAD_MAX
    // bytes, delivered at oxi_scratch_ptr). See abi.md 5.4.
    for c in &i.callbacks {
        let blobs = c
            .params
            .iter()
            .filter(|p| matches!(p.ty, IdlTy::Str | IdlTy::Bytes))
            .count();
        if blobs > 1 {
            return Err(format!(
                "callback {}.{} has {blobs} str/bytes parameters; at most one is allowed (single scratch region)",
                i.name, c.name
            ));
        }
        if c.params.iter().any(|p| matches!(p.ty, IdlTy::Callback(_))) {
            return Err(format!(
                "callback {}.{} cannot take a callback parameter",
                i.name, c.name
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use WasmTy::{F64, I32, I64};
    const LOG: &str = EXAMPLE_LOG_IDL;
    const STATE: &str = EXAMPLE_STATE_IDL;

    #[test]
    fn log_example_maps_to_plain_imports() {
        let ifs = parse(LOG).unwrap();
        assert_eq!(ifs.len(), 1);
        let log = &ifs[0];
        assert_eq!(log.import_module(), "host:log@1");
        let imports = log.wasm_imports();
        // write(self, level: u8, msg: str)
        assert_eq!(imports[0].name, "write");
        assert_eq!(imports[0].params, vec![I32, I32, I32, I32]);
        assert_eq!(imports[0].results.len(), 0);
    }

    #[test]
    fn state_example_covers_results_handles_callbacks() {
        let ifs = parse(STATE).unwrap();
        let st = &ifs[0];
        assert_eq!(st.import_module(), "host:state@1");
        let by = |n: &str| st.wasm_imports().into_iter().find(|i| i.name == n).unwrap();
        // open(self, key: str) -> result<Slot>  => (i32,i32,i32) -> (i32 status, i32 handle)
        assert_eq!(by("open").params, vec![I32, I32, I32]);
        assert_eq!(by("open").results, vec![I32, I32]);
        // get_i64(self, slot) -> result<i64> => (i32,i32) -> (i32, i64)
        assert_eq!(by("get_i64").results, vec![I32, I64]);
        // read_str(self, slot) -> result<str> => (self, slot, out_ptr, out_cap) -> (status, len)
        assert_eq!(by("read_str").params, vec![I32, I32, I32, I32]);
        assert_eq!(by("read_str").results, vec![I32, I32]);
        // set_f64(self, slot, v: f64) -> result<void>
        assert_eq!(by("set_f64").params, vec![I32, I32, F64]);
        assert_eq!(by("set_f64").results, vec![I32]);
        // watch(self, slot, cb) : callback = i32
        assert_eq!(by("watch").params, vec![I32, I32, I32]);
        let cbs = st.wasm_callback_exports();
        assert_eq!(cbs[0].name, "cb:host:state@1.State.OnChange");
        assert_eq!(cbs[0].params, vec![I32, I32, I32, I32]); // closure, slot, key (ptr, len)
    }

    #[test]
    fn errors_have_positions() {
        let e = parse("interface X \"host:x\" @1 { fn f(a: nope); }").unwrap_err();
        assert!(e.msg.contains("unknown type"), "{e}");
        assert_eq!(e.line, 1);
        assert!(parse("interface X \"x\" @1 {}").is_err());
        assert!(parse("interface X \"host:x\" @0 {}").is_err());
        assert!(parse("interface X \"host:x\" @1 { fn f() -> str; }").is_err());
        assert!(parse("interface X \"host:x\" @1 { fn f(); fn f(); }").is_err());
        assert!(parse("interface X \"host:x\" @1 { fn f() }").is_err());
        assert!(parse("interface X \"host:x\" @1 { fn f(a: i32, a: i32); }").is_err());
        assert!(parse("interface X \"host:x\" @1 { } interface Y \"host:x\" @1 { }").is_err());
    }

    #[test]
    fn empty_and_comments() {
        assert_eq!(parse("// nothing\n").unwrap(), vec![]);
    }

    #[test]
    fn ui_idl_parses_with_expected_signatures() {
        let ifs = parse(UI_IDL).unwrap();
        assert_eq!(ifs.len(), 1);
        let ui = &ifs[0];
        assert_eq!(ui.import_module(), "host:ui@1");
        let by = |n: &str| ui.wasm_imports().into_iter().find(|i| i.name == n).unwrap();
        assert_eq!(by("get_i64").params, vec![I32, I32, I32]);
        assert_eq!(by("get_i64").results, vec![I32, I64]);
        assert_eq!(by("set_bool").params, vec![I32, I32, I32, I32]);
        assert_eq!(by("set_bool").results, vec![I32]);
        assert_eq!(by("get_str").params, vec![I32, I32, I32, I32, I32]);
        assert_eq!(by("get_str").results, vec![I32, I32]);
        assert_eq!(by("request_render").params, vec![I32]);
        assert_eq!(by("request_render").results, vec![]);
        assert_eq!(by("on_action").params, vec![I32, I32, I32, I32]);
        assert_eq!(by("on_action").results, vec![I32]);
        assert_eq!(by("watch").params, vec![I32, I32, I32]);
        assert_eq!(by("watch").results, vec![I32]);
        assert_eq!(by("on_change").params, vec![I32, I32, I32, I32]);
        assert_eq!(by("on_change").results, vec![I32]);
        assert_eq!(by("set_interval").results, vec![I32, I32]);
        let cbs = ui.wasm_callback_exports();
        assert_eq!(cbs[0].name, "cb:host:ui@1.Ui.OnAction");
        assert_eq!(cbs[0].params, vec![I32, I32, I32]);
        assert_eq!(cbs[1].name, "cb:host:ui@1.Ui.OnTimer");
        assert_eq!(cbs[1].params, vec![I32, I32, I64]);
        assert_eq!(cbs[2].name, "cb:host:ui@1.Ui.OnChange");
        assert_eq!(cbs[2].params, vec![I32, I32, I32]);
    }

    #[test]
    fn storage_idl_parses_with_expected_signatures() {
        let ifs = parse(STORAGE_IDL).unwrap();
        assert_eq!(ifs.len(), 1);
        let st = &ifs[0];
        assert_eq!(st.import_module(), "host:storage@1");
        let by = |n: &str| st.wasm_imports().into_iter().find(|i| i.name == n).unwrap();
        assert_eq!(by("get").results, vec![I32, I32]);
        assert_eq!(by("set").params, vec![I32, I32, I32, I32, I32]);
        assert_eq!(by("set").results, vec![I32]);
        assert_eq!(by("remove").results, vec![I32]);
        assert_eq!(by("persistent").params, vec![I32]);
        assert_eq!(by("persistent").results, vec![I32]);
    }

    #[test]
    fn http_idl_parses_with_expected_signatures() {
        let ifs = parse(HTTP_IDL).unwrap();
        assert_eq!(ifs.len(), 1);
        let h = &ifs[0];
        assert_eq!(h.import_module(), "host:http@1");
        let by = |n: &str| h.wasm_imports().into_iter().find(|i| i.name == n).unwrap();
        // self + 4 strings (ptr, len) + bool + closure
        assert_eq!(by("request").params.len(), 1 + 8 + 1 + 1);
        assert_eq!(by("request").results, vec![I32, I32]);
        assert_eq!(by("read").results, vec![I32, I32]);
        assert_eq!(by("cancel").results, vec![I32]);
        let cbs = h.wasm_callback_exports();
        assert_eq!(cbs[0].name, "cb:host:http@1.Http.OnEvent");
        assert_eq!(cbs[0].params, vec![I32, I32, I32, I32]);
    }
    #[test]
    fn canvas_idl_parses_with_expected_signatures() {
        let ifs = parse(CANVAS_IDL).unwrap();
        assert_eq!(ifs.len(), 1);
        let c = &ifs[0];
        assert_eq!(c.import_module(), "host:canvas@1");
        let by = |n: &str| c.wasm_imports().into_iter().find(|i| i.name == n).unwrap();
        assert_eq!(by("width").results, vec![I32]);
        assert_eq!(by("rgb").params, vec![I32, I32, I32, I32]);
        assert_eq!(by("rgb").results, vec![I32]);
        assert_eq!(by("clear").results, Vec::<WasmTy>::new());
        // self + 4 f64 + color + fill
        assert_eq!(by("rect").params, vec![I32, F64, F64, F64, F64, I32, I32]);
        assert_eq!(by("circle").params, vec![I32, F64, F64, F64, I32, I32]);
        // self + 2 f64 + str (ptr, len) + color + scale
        assert_eq!(by("text").params, vec![I32, F64, F64, I32, I32, I32, I32]);
        assert_eq!(by("dropped").results, vec![I32]);
        let cbs = c.wasm_callback_exports();
        assert_eq!(cbs[0].name, "cb:host:canvas@1.Canvas.OnFrame");
        assert_eq!(cbs[0].params, vec![I32, I64]);
    }
    #[test]
    fn clock_and_fs_idl_parse_with_expected_signatures() {
        let c = &parse(CLOCK_IDL).unwrap()[0];
        assert_eq!(c.import_module(), "host:clock@1");
        let by = |i: &Interface, n: &str| i.wasm_imports().into_iter().find(|w| w.name == n).unwrap();
        assert_eq!(by(c, "now").results, vec![I64]);
        assert_eq!(by(c, "monotonic").results, vec![I64]);
        let fs = &parse(FS_IDL).unwrap()[0];
        assert_eq!(fs.import_module(), "host:fs@1");
        // self + dir + path (ptr, len) + offset + len, then the out buffer (ptr, cap)
        assert_eq!(by(fs, "read").params, vec![I32, I32, I32, I32, I64, I32, I32, I32]);
        // self + dir + path + data (ptr, len)
        assert_eq!(by(fs, "write_file").params, vec![I32, I32, I32, I32, I32, I32]);
        assert_eq!(by(fs, "write_file").results, vec![I32]);
        assert_eq!(by(fs, "root").results, vec![I32, I32]);
        assert_eq!(by(fs, "is_read_only").results, vec![I32]);
    }
    #[test]
    fn proc_and_net_idl_parse_with_expected_signatures() {
        let p = &parse(PROC_IDL).unwrap()[0];
        assert_eq!(p.import_module(), "host:proc@1");
        let by = |i: &Interface, n: &str| i.wasm_imports().into_iter().find(|w| w.name == n).unwrap();
        // self + cmd + value (ptr, len)
        assert_eq!(by(p, "arg").params, vec![I32, I32, I32, I32]);
        assert_eq!(by(p, "run").results, vec![I32, I32]);
        let n = &parse(NET_IDL).unwrap()[0];
        assert_eq!(n.import_module(), "host:net@1");
        // self + conn + data (ptr, len) + timeout
        assert_eq!(by(n, "write").params, vec![I32, I32, I32, I32, I32]);
        assert_eq!(by(n, "connect").results, vec![I32, I32]);
    }

    #[test]
    fn iso_tx_rx_idl_parse_with_expected_signatures() {
        let by = |i: &Interface, n: &str| i.wasm_imports().into_iter().find(|w| w.name == n).unwrap();
        let tx = &parse(TX_IDL).unwrap()[0];
        assert_eq!(tx.import_module(), "host:tx@1");
        // self + data (ptr, len) + cb
        assert_eq!(by(tx, "send_begin").params, vec![I32, I32, I32, I32]);
        assert_eq!(by(tx, "send_begin").results, vec![I32, I32]);
        assert_eq!(by(tx, "try_send").params, vec![I32, I32, I32]);
        let rx = &parse(RX_IDL).unwrap()[0];
        assert_eq!(rx.import_module(), "host:rx@1");
        assert_eq!(by(rx, "recv_begin").params, vec![I32, I32]);
        assert_eq!(by(rx, "take").params, vec![I32, I32, I32, I32]);
        let iso = &parse(ISO_IDL).unwrap()[0];
        assert_eq!(iso.import_module(), "host:iso@1");
        // self + entry + chan + end + arg + cb
        assert_eq!(by(iso, "start_begin").params, vec![I32; 6]);
        assert_eq!(by(iso, "channel").results, vec![I32, I32]);
        assert_eq!(rx.wasm_callback_exports()[0].name, "cb:host:rx@1.Rx.Done");
        assert_eq!(iso.wasm_callback_exports()[0].name, "cb:host:iso@1.Iso.Done");
    }

    #[test]
    fn timer_idl_parses_with_expected_signatures() {
        let ifs = parse(TIMER_IDL).unwrap();
        assert_eq!(ifs.len(), 1);
        let t = &ifs[0];
        assert_eq!(t.import_module(), "host:timer@1");
        let by = |n: &str| t.wasm_imports().into_iter().find(|i| i.name == n).unwrap();
        // self + ms + cb
        assert_eq!(by("sleep_begin").params, vec![I32, I32, I32]);
        assert_eq!(by("sleep_begin").results, vec![I32, I32]);
        // self + op
        assert_eq!(by("op_cancel").params, vec![I32, I32]);
        assert_eq!(by("op_cancel").results, vec![I32]);
        let cbs = t.wasm_callback_exports();
        assert_eq!(cbs.len(), 1);
        assert_eq!(cbs[0].name, "cb:host:timer@1.Timer.Done");
        // env + op + status + value
        assert_eq!(cbs[0].params, vec![I32, I32, I32, I32]);
    }

    // ---- `async fn` (A4) ----

    const TIMER_EXPLICIT: &str = r#"
interface Timer "host:timer" @1 {
  handle Op;
  callback Done(op: Op, status: i32, value: i32);
  fn sleep_begin(ms: u32, cb: Done) -> result<Op>;
  fn op_cancel(op: Op) -> result<void>;
}"#;

    #[test]
    fn async_fn_sugar_expands_to_the_a1_timer_members() {
        let sugar = &parse(TIMER_IDL).unwrap()[0];
        let explicit = &parse(TIMER_EXPLICIT).unwrap()[0];
        assert_eq!(sugar.wasm_imports(), explicit.wasm_imports());
        assert_eq!(sugar.wasm_callback_exports(), explicit.wasm_callback_exports());
        assert_eq!(sugar.fns, explicit.fns);
        assert_eq!(sugar.handles, explicit.handles);
        assert_eq!(sugar.callbacks, explicit.callbacks);
        assert_eq!(sugar.asyncs.len(), 1);
        assert_eq!(sugar.asyncs[0].member_name(), "sleep_async");
        assert_eq!(sugar.asyncs[0].begin, "sleep_begin");
        assert!(sugar.is_generated_async_member("sleep_begin"));
        assert!(sugar.is_generated_async_member("op_cancel"));
        assert!(!sugar.is_generated_async_member("sleep"));
    }

    /// The channel and isolate interfaces were hand-written before the sugar; F3 rewrote them with `async fn`
    /// so that programs can `await` a send, a receive and an isolate start. The ABI must stay the same
    /// (additive in `@1`): every old import with its old type.
    #[test]
    fn async_fn_sugar_keeps_the_channel_and_isolate_abi() {
        const TX_OLD: &str = r#"interface Tx "host:tx" @1 {
  handle Op;
  callback Done(op: Op, status: i32, value: i32);
  fn send_begin(data: bytes, cb: Done) -> result<Op>;
  fn try_send(data: bytes) -> result<void>;
  fn close() -> result<void>;
  fn op_cancel(op: Op) -> result<void>;
}"#;
        const RX_OLD: &str = r#"interface Rx "host:rx" @1 {
  handle Op;
  callback Done(op: Op, status: i32, value: i32);
  fn recv_begin(cb: Done) -> result<Op>;
  fn take(op: Op) -> result<bytes>;
  fn op_cancel(op: Op) -> result<void>;
}"#;
        const ISO_OLD: &str = r#"interface Iso "host:iso" @1 {
  handle Chan;
  handle Op;
  callback Done(op: Op, status: i32, value: i32);
  fn channel(capacity: i32) -> result<Chan>;
  fn channel_with_length(capacity: i32, length: i32) -> result<Chan>;
  fn start_begin(entry: i32, chan: Chan, end: i32, arg: i32, cb: Done) -> result<Op>;
  fn start2_begin(entry: i32, chan: Chan, end: i32, chan2: Chan, end2: i32, arg: i32, cb: Done) -> result<Op>;
  fn op_cancel(op: Op) -> result<void>;
}"#;
        for (now, old) in [(TX_IDL, TX_OLD), (RX_IDL, RX_OLD), (ISO_IDL, ISO_OLD)] {
            let now = &parse(now).unwrap()[0];
            let old = &parse(old).unwrap()[0];
            let sorted = |i: &Interface| {
                let mut v: Vec<_> = i.wasm_imports().into_iter().map(|w| (w.name.clone(), w.params.clone(), w.results.clone())).collect();
                v.sort_by(|a, b| a.0.cmp(&b.0));
                v
            };
            // every pre-F3 import still exists with the same wasm type (new ones are additions)
            let now_imports = sorted(now);
            for o in sorted(old) {
                assert!(now_imports.contains(&o), "{}: the import {} changed or is gone", now.name, o.0);
            }
            assert_eq!(now.wasm_callback_exports(), old.wasm_callback_exports(), "{}", now.name);
        }
        let tx = &parse(TX_IDL).unwrap()[0];
        assert_eq!(tx.asyncs[0].member_name(), "send_async");
        let rx = &parse(RX_IDL).unwrap()[0];
        assert_eq!(rx.asyncs[0].member_name(), "recv_async");
        assert_eq!(rx.asyncs[0].take.as_deref(), Some("recv_take"));
        // the older `take` stays (hand-written modules call it) and is not hidden
        assert!(rx.find_fn("take").is_some() && !rx.is_generated_async_member("take"));
        let iso = &parse(ISO_IDL).unwrap()[0];
        let members: Vec<_> = iso.asyncs.iter().map(IdlAsync::member_name).collect();
        // G3 (D-64) added `start_conn_supervised`: the first three are the F3 ones, unchanged
        assert_eq!(members, ["start_async", "start2_async", "start_supervised_async", "start_conn_supervised_async"]);
        assert!(iso.is_generated_async_member("start_supervised_begin"));
        assert!(!iso.is_generated_async_member("failure_report") && !iso.is_generated_async_member("channel"));
    }

    #[test]
    fn async_fn_results_scalar_handle_and_pulled() {
        let net = &parse(NET_IDL).unwrap()[0];
        let by = |n: &str| net.wasm_imports().into_iter().find(|w| w.name == n).unwrap();
        // self + index + timeout + cb -> (status, op)
        assert_eq!(by("connect_begin").params, vec![I32, I32, I32, I32]);
        assert_eq!(by("connect_begin").results, vec![I32, I32]);
        // self + conn + max + timeout + cb
        assert_eq!(by("recv_begin").params, vec![I32, I32, I32, I32, I32]);
        // self + conn + data (ptr, len) + timeout + cb
        assert_eq!(by("write_begin").params, vec![I32, I32, I32, I32, I32, I32]);
        assert_eq!(by("op_cancel").params, vec![I32, I32]);
        assert_eq!(by("op_cancel").results, vec![I32]);
        assert!(net.find_fn("recv_take").is_none(), "an i32 result needs no take");
        // the callback is exported once, and only used ones are exported by the compiler
        assert_eq!(net.wasm_callback_exports().len(), 1);
        assert_eq!(net.wasm_callback_exports()[0].name, "cb:host:net@1.Net.Done");
        let fs = &parse(FS_IDL).unwrap()[0];
        let by = |n: &str| fs.wasm_imports().into_iter().find(|w| w.name == n).unwrap();
        // self + dir + op + (out_ptr, out_cap)
        assert_eq!(by("read_take").params, vec![I32, I32, I32, I32]);
        assert_eq!(by("read_take").results, vec![I32, I32]);
        assert_eq!(by("read_str_take").results, vec![I32, I32]);
        assert!(fs.find_fn("write_file_take").is_none());
        // the interface still has every pre-A4 import with its old type (additive)
        assert_eq!(by("write_file").params, vec![I32, I32, I32, I32, I32, I32]);
        let proc = &parse(PROC_IDL).unwrap()[0];
        assert_eq!(proc.asyncs[0].member_name(), "run_async");
        assert_eq!(proc.find_fn("run_begin").unwrap().ret, IdlRet::Result(Some(IdlTy::Handle("Op".into()))));
        // a program-visible name lookup
        assert_eq!(fs.async_of("read_async").unwrap().take.as_deref(), Some("read_take"));
        assert_eq!(fs.async_of("read_take").unwrap().name, "read");
        assert!(fs.async_of("read").is_none());
    }

    #[test]
    fn async_fn_explicit_declarations_must_match_and_errors_are_refused() {
        // explicit Op/Done/op_cancel before or after are accepted when they have the generated shape
        let ok = r#"interface X "host:x" @1 {
          async fn f(a: i32) -> result<bool>;
          handle Op;
          callback Done(op: Op, status: i32, value: i32);
          fn op_cancel(op: Op) -> result<void>;
        }"#;
        assert_eq!(parse(ok).unwrap()[0].fns.len(), 2);
        let bad = [
            // wrong Done
            r#"interface X "host:x" @1 { handle Op; callback Done(op: Op); async fn f() -> result<void>; }"#,
            // wrong op_cancel
            r#"interface X "host:x" @1 { handle Op; fn op_cancel(op: Op); async fn f() -> result<void>; }"#,
            // a result that does not fit `value`
            r#"interface X "host:x" @1 { async fn f() -> result<i64>; }"#,
            r#"interface X "host:x" @1 { async fn f() -> result<f32>; }"#,
            r#"interface X "host:x" @1 { handle Op; async fn f() -> result<Op>; }"#,
            // a plain return
            r#"interface X "host:x" @1 { async fn f(); }"#,
            r#"interface X "host:x" @1 { async fn f() -> i32; }"#,
            // reserved parameter name, callback parameter
            r#"interface X "host:x" @1 { async fn f(cb: i32) -> result<void>; }"#,
            // collisions with generated names
            r#"interface X "host:x" @1 { fn f_begin(); async fn f() -> result<void>; }"#,
            r#"interface X "host:x" @1 { fn g_take(); async fn g() -> result<str>; }"#,
            r#"interface X "host:x" @1 { async fn f() -> result<void>; async fn f() -> result<void>; }"#,
            r#"interface X "host:x" @1 { fn f_async(); async fn f() -> result<void>; }"#,
            // `async` without `fn`
            r#"interface X "host:x" @1 { async f() -> result<void>; }"#,
        ];
        for src in bad {
            assert!(parse(src).is_err(), "should be refused: {src}");
        }
    }

    // ---- `enum` / `record` / `result<T, Record>` (G2) ----

    const REC: &str = r#"
interface Q "host:q" @1 {
  handle Op;
  callback Done(op: Op, status: i32, value: i32);
  enum Why { A = 16, B, Other = 30 }
  fn what(id: i32) -> result<str>;
  record Failed { id: i32 = value; why: Why = status; what: str = what; more: str? = what; }
  async fn go(x: i32) -> result<i32, Failed>;
}"#;

    #[test]
    fn a_record_error_is_parsed_and_the_abi_of_the_async_fn_does_not_change() {
        let q = &parse(REC).unwrap()[0];
        assert_eq!(q.enums[0].members, vec![("A".to_string(), 16), ("B".to_string(), 17), ("Other".to_string(), 30)]);
        assert_eq!(q.records[0].fields.len(), 4);
        assert_eq!(q.records[0].fields[3].ty, IdlFieldTy::OptStr);
        assert_eq!(q.records[0].fields[2].source, IdlSource::Pull("what".into()));
        assert_eq!(q.asyncs[0].error.as_deref(), Some("Failed"));
        // the same imports as `async fn go(x: i32) -> result<i32>`: self + x + cb -> (status, op)
        let by = |n: &str| q.wasm_imports().into_iter().find(|w| w.name == n).unwrap();
        assert_eq!(by("go_begin").params, vec![I32, I32, I32]);
        assert_eq!(by("go_begin").results, vec![I32, I32]);
        assert!(q.find_fn("go_take").is_none(), "an i32 result needs no take");
    }

    #[test]
    fn the_isolate_failure_record_of_the_bundled_interface_is_well_formed() {
        let iso = &parse(ISO_IDL).unwrap()[0];
        let sup = iso.asyncs.iter().find(|a| a.name == "start_supervised").unwrap();
        assert_eq!(sup.error.as_deref(), Some("IsolateFailed"));
        // the connection start is supervised too (H1): same typed failure; the plain starts keep the `i32` status
        let conn = iso.asyncs.iter().find(|a| a.name == "start_conn_supervised").unwrap();
        assert_eq!(conn.error.as_deref(), Some("IsolateFailed"));
        assert!(iso.asyncs.iter().filter(|a| a.name != "start_supervised" && a.name != "start_conn_supervised").all(|a| a.error.is_none()));
        let reason = &iso.enums.iter().find(|e| e.name == "FailureReason").unwrap().members;
        // the values are the status codes; the last member is the catch-all
        assert_eq!(reason[..5], [("Trapped".to_string(), 16), ("OutOfFuel".to_string(), 17), ("OutOfMemory".to_string(), 18), ("TimeLimit".to_string(), 19), ("Cancelled".to_string(), 20)]);
        assert_eq!(reason.last().unwrap().0, "Refused");
        let rec = &iso.records[0];
        let names: Vec<_> = rec.fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["id", "path", "name", "reason", "message", "report"]);
    }

    #[test]
    fn bad_records_and_error_types_are_refused_with_a_message() {
        let with = |decl: &str, f: &str| format!("interface Q \"host:q\" @1 {{\n handle Op;\n callback Done(op: Op, status: i32, value: i32);\n enum Why {{ A = 1, B }}\n fn p(id: i32) -> result<str>;\n {decl}\n {f}\n}}");
        let err = |src: String| parse(&src).unwrap_err().to_string();
        let fine = "record R { w: Why = status; s: str = p; }";
        assert!(parse(&with(fine, "async fn go() -> result<i32, R>;")).is_ok());
        assert!(err(with(fine, "async fn go() -> result<i32, Nope>;")).contains("unknown record `Nope`"));
        assert!(err(with(fine, "fn go() -> result<i32, R>;")).contains("only an `async fn`"));
        assert!(err(with("record R { s: str = p; }", "")).contains("exactly one field must have the source `status`"));
        assert!(err(with("record R { w: Why = status; x: Why = status; }", "")).contains("exactly one field"));
        assert!(err(with("record R { w: Why = status; s: str = missing; }", "")).contains("`missing`"));
        assert!(err(with("record R { w: Why = status; s: i32 = p; }", "")).contains("`str` or `str?`"));
        assert!(err(with("record R { w: i32 = status; }", "")).contains("must be an enum"));
        assert!(err(with("record R { w: Why = status; s: str = value; }", "")).contains("must be `i32`"));
        assert!(err(with("record R { w: Why = status; w: str = p; }", "")).contains("duplicate field"));
        assert!(err(with("record R { w: Nope = status; }", "")).contains("must be `i32`, `str`, `str?` or an enum"));
        assert!(err(with("enum Why { C }", "")).contains("at least two members"));
        assert!(err(with("enum Z { C = 1, D = 1 }", "")).contains("already used"));
        assert!(err(with("enum Z { C = 2147483647, D }", "")).contains("above 2147483647"));
        assert!(err(with("record Why { w: Why = status; }", "")).contains("duplicate type name"));
    }
}
