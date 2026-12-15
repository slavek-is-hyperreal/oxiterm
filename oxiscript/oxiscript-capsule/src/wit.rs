//! A parser for the subset of WIT (the Wasm Component Model's interface language) that capsules use.
//!
//! Supported: `package`, `interface` (record, variant, enum, `type` alias, `name: func(..) -> T;`) and
//! `world` with `export <interface>;` / `export name: func(..);`. Types: `bool`, `u8..u64`, `s8..s64`,
//! `f32`, `f64`, `string`, `list<T>`, `option<T>`, `result<T, E>` (either side may be `_` or absent) and
//! names of the types above. Everything else (`char`, `tuple`, `flags`, `resource`, `use`, imports,
//! `stream`, `future`, `own`/`borrow`) is refused with a message that names it: a capsule never silently
//! loses part of its interface. Type names are global across all interfaces of one file.
//!
//! Written here instead of linking `wit-parser`: the subset is small, the build is offline, and the
//! errors are ours to test.

use std::collections::HashMap;
use std::fmt;

/// Deepest nesting of `list<option<...>>` and of named types accepted.
pub const MAX_DEPTH: usize = 24;
/// Most declarations (types and functions) in one file.
pub const MAX_ITEMS: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ty {
    Bool,
    U8,
    U16,
    U32,
    U64,
    S8,
    S16,
    S32,
    S64,
    F32,
    F64,
    String,
    List(Box<Ty>),
    Option(Box<Ty>),
    Result(Option<Box<Ty>>, Option<Box<Ty>>),
    Named(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypeDef {
    Record(Vec<(String, Ty)>),
    Variant(Vec<(String, Option<Ty>)>),
    Enum(Vec<String>),
    Alias(Ty),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Func {
    pub name: String,
    pub params: Vec<(String, Ty)>,
    pub result: Option<Ty>,
    /// The interface the function was declared in (`None` for an inline world export).
    pub interface: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wit {
    /// `ns:name` of the `package` line, without a version.
    pub package: Option<String>,
    /// Declaration order is kept (the generator emits types in it).
    pub types: Vec<(String, TypeDef)>,
    /// The functions the capsule exports, in declaration order.
    pub exports: Vec<Func>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WitError {
    pub line: u32,
    pub col: u32,
    pub msg: String,
}

impl fmt::Display for WitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "wit:{}:{}: {}", self.line, self.col, self.msg)
    }
}

impl std::error::Error for WitError {}

/// How a type looks to the canonical ABI, with names and aliases resolved. Option, result, enum and
/// variant are all "variant": a discriminant and an optional payload per case.
#[derive(Clone, Debug)]
pub enum Shape<'a> {
    Bool,
    Int(IntKind),
    F32,
    F64,
    Str,
    List(&'a Ty),
    Record(Vec<&'a Ty>),
    Variant(Vec<Option<&'a Ty>>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntKind {
    U8,
    U16,
    U32,
    U64,
    S8,
    S16,
    S32,
    S64,
}

impl IntKind {
    pub fn bytes(self) -> u32 {
        match self {
            IntKind::U8 | IntKind::S8 => 1,
            IntKind::U16 | IntKind::S16 => 2,
            IntKind::U32 | IntKind::S32 => 4,
            IntKind::U64 | IntKind::S64 => 8,
        }
    }
    pub fn signed(self) -> bool {
        matches!(self, IntKind::S8 | IntKind::S16 | IntKind::S32 | IntKind::S64)
    }
    pub fn range(self) -> (i128, i128) {
        let bits = self.bytes() * 8;
        if self.signed() {
            (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1)
        } else {
            (0, (1i128 << bits) - 1)
        }
    }
}

impl Wit {
    /// The definition behind a type name (aliases are not followed here).
    pub fn def(&self, name: &str) -> Option<&TypeDef> {
        self.types.iter().find(|(n, _)| n == name).map(|(_, d)| d)
    }

    /// Resolve a type one level: names and aliases are followed, constructors are looked through.
    pub fn shape<'a>(&'a self, ty: &'a Ty) -> Shape<'a> {
        match ty {
            Ty::Bool => Shape::Bool,
            Ty::U8 => Shape::Int(IntKind::U8),
            Ty::U16 => Shape::Int(IntKind::U16),
            Ty::U32 => Shape::Int(IntKind::U32),
            Ty::U64 => Shape::Int(IntKind::U64),
            Ty::S8 => Shape::Int(IntKind::S8),
            Ty::S16 => Shape::Int(IntKind::S16),
            Ty::S32 => Shape::Int(IntKind::S32),
            Ty::S64 => Shape::Int(IntKind::S64),
            Ty::F32 => Shape::F32,
            Ty::F64 => Shape::F64,
            Ty::String => Shape::Str,
            Ty::List(t) => Shape::List(t),
            Ty::Option(t) => Shape::Variant(vec![None, Some(t)]),
            Ty::Result(ok, err) => Shape::Variant(vec![ok.as_deref(), err.as_deref()]),
            Ty::Named(n) => match self.def(n) {
                Some(TypeDef::Record(fs)) => Shape::Record(fs.iter().map(|(_, t)| t).collect()),
                Some(TypeDef::Variant(cs)) => Shape::Variant(cs.iter().map(|(_, t)| t.as_ref()).collect()),
                Some(TypeDef::Enum(cs)) => Shape::Variant(cs.iter().map(|_| None).collect()),
                Some(TypeDef::Alias(t)) => self.shape(t),
                // `parse` refuses unknown names, so this is a hand-built `Wit`.
                None => Shape::Record(Vec::new()),
            },
        }
    }
}

// ---------------------------------------------------------------- lexer

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tok {
    Id(String),
    Sym(char),
    Arrow,
    Eof,
}

struct Lexer<'a> {
    src: &'a [u8],
    pos: usize,
    line: u32,
    col: u32,
}

type Spanned = (Tok, u32, u32);

fn lex(src: &str) -> Result<Vec<Spanned>, WitError> {
    let mut l = Lexer { src: src.as_bytes(), pos: 0, line: 1, col: 1 };
    let mut out = Vec::new();
    loop {
        l.skip_trivia()?;
        let (line, col) = (l.line, l.col);
        let Some(&b) = l.src.get(l.pos) else {
            out.push((Tok::Eof, line, col));
            return Ok(out);
        };
        if b == b'-' && l.src.get(l.pos + 1) == Some(&b'>') {
            l.bump();
            l.bump();
            out.push((Tok::Arrow, line, col));
        } else if b.is_ascii_alphanumeric() || b == b'%' || b == b'_' {
            let start = l.pos;
            while let Some(&c) = l.src.get(l.pos) {
                if c.is_ascii_alphanumeric() || matches!(c, b'-' | b'%' | b'_') {
                    // `->` ends an identifier: `f: func() -> u32` has a space, but `a->b` must not eat the dash.
                    if c == b'-' && l.src.get(l.pos + 1) == Some(&b'>') {
                        break;
                    }
                    l.bump();
                } else {
                    break;
                }
            }
            let text = std::str::from_utf8(&l.src[start..l.pos]).unwrap_or("").to_string();
            out.push((Tok::Id(text), line, col));
        } else if matches!(b, b':' | b';' | b',' | b'(' | b')' | b'{' | b'}' | b'<' | b'>' | b'=' | b'@' | b'.' | b'/' | b'*') {
            l.bump();
            out.push((Tok::Sym(b as char), line, col));
        } else {
            let shown = if b.is_ascii_graphic() { (b as char).to_string() } else { format!("byte 0x{b:02x}") };
            return Err(WitError { line, col, msg: format!("unexpected character `{shown}`") });
        }
    }
}

impl Lexer<'_> {
    fn bump(&mut self) {
        if let Some(&b) = self.src.get(self.pos) {
            self.pos += 1;
            if b == b'\n' {
                self.line += 1;
                self.col = 1;
            } else {
                self.col += 1;
            }
        }
    }

    fn skip_trivia(&mut self) -> Result<(), WitError> {
        loop {
            match self.src.get(self.pos) {
                Some(b) if b.is_ascii_whitespace() => self.bump(),
                Some(b'/') if self.src.get(self.pos + 1) == Some(&b'/') => {
                    while self.src.get(self.pos).is_some_and(|&b| b != b'\n') {
                        self.bump();
                    }
                }
                Some(b'/') if self.src.get(self.pos + 1) == Some(&b'*') => {
                    let (line, col) = (self.line, self.col);
                    self.bump();
                    self.bump();
                    let mut depth = 1u32;
                    while depth > 0 {
                        match (self.src.get(self.pos), self.src.get(self.pos + 1)) {
                            (None, _) => return Err(WitError { line, col, msg: "unterminated block comment".into() }),
                            (Some(b'*'), Some(b'/')) => {
                                self.bump();
                                self.bump();
                                depth -= 1;
                            }
                            (Some(b'/'), Some(b'*')) => {
                                self.bump();
                                self.bump();
                                depth += 1;
                            }
                            _ => self.bump(),
                        }
                    }
                }
                _ => return Ok(()),
            }
        }
    }
}

// ---------------------------------------------------------------- parser

struct Parser {
    toks: Vec<Spanned>,
    at: usize,
}

struct Interface {
    name: String,
    funcs: Vec<Func>,
}

fn show(t: &Tok) -> String {
    match t {
        Tok::Id(s) => format!("`{s}`"),
        Tok::Sym(c) => format!("`{c}`"),
        Tok::Arrow => "`->`".into(),
        Tok::Eof => "the end of the file".into(),
    }
}

/// Words the subset knows about but does not support, with the reason shown to the user.
fn unsupported(word: &str) -> Option<&'static str> {
    Some(match word {
        "char" => "`char` is not supported in this slice (use `u32`)",
        "tuple" => "`tuple` is not supported in this slice (use a `record`)",
        "flags" => "`flags` is not supported in this slice (use a `record` of `bool`)",
        "resource" | "own" | "borrow" => "resources are not supported in this slice",
        "stream" | "future" | "error-context" => "`stream`, `future` and `error-context` are not supported (async capsules wait for channels)",
        "use" => "`use` is not supported in this slice: put the types in one file",
        "import" => "a capsule world cannot import in this slice (capabilities come through `[capsules] needs`)",
        "include" => "`include` is not supported in this slice",
        "f16" | "s128" | "u128" => "this numeric type does not exist in WIT or is not supported",
        _ => return None,
    })
}

impl Parser {
    fn peek(&self) -> &Tok {
        &self.toks[self.at.min(self.toks.len() - 1)].0
    }
    fn pos(&self) -> (u32, u32) {
        let t = &self.toks[self.at.min(self.toks.len() - 1)];
        (t.1, t.2)
    }
    fn bump(&mut self) -> Tok {
        let t = self.peek().clone();
        if self.at < self.toks.len() - 1 {
            self.at += 1;
        }
        t
    }
    fn err<T>(&self, msg: impl Into<String>) -> Result<T, WitError> {
        let (line, col) = self.pos();
        Err(WitError { line, col, msg: msg.into() })
    }
    fn sym(&mut self, c: char) -> Result<(), WitError> {
        if *self.peek() == Tok::Sym(c) {
            self.bump();
            Ok(())
        } else {
            self.err(format!("expected `{c}`, found {}", show(self.peek())))
        }
    }
    fn eat_sym(&mut self, c: char) -> bool {
        if *self.peek() == Tok::Sym(c) {
            self.bump();
            true
        } else {
            false
        }
    }
    fn ident(&mut self) -> Result<String, WitError> {
        match self.peek().clone() {
            Tok::Id(s) => {
                self.bump();
                let name = s.strip_prefix('%').unwrap_or(&s).to_string();
                valid_name(&name).map_err(|m| {
                    let (line, col) = self.pos();
                    WitError { line, col, msg: m }
                })?;
                Ok(name)
            }
            t => self.err(format!("expected a name, found {}", show(&t))),
        }
    }
    fn kw(&self, k: &str) -> bool {
        matches!(self.peek(), Tok::Id(s) if s == k)
    }

    fn ty(&mut self, depth: usize) -> Result<Ty, WitError> {
        if depth > MAX_DEPTH {
            return self.err(format!("type nesting deeper than {MAX_DEPTH}"));
        }
        let name = match self.peek().clone() {
            Tok::Id(s) => s,
            t => return self.err(format!("expected a type, found {}", show(&t))),
        };
        if let Some(why) = unsupported(&name) {
            return self.err(why);
        }
        self.bump();
        Ok(match name.as_str() {
            "bool" => Ty::Bool,
            "u8" => Ty::U8,
            "u16" => Ty::U16,
            "u32" => Ty::U32,
            "u64" => Ty::U64,
            "s8" => Ty::S8,
            "s16" => Ty::S16,
            "s32" => Ty::S32,
            "s64" => Ty::S64,
            "f32" => Ty::F32,
            "f64" => Ty::F64,
            "string" => Ty::String,
            "list" => {
                self.sym('<')?;
                let t = self.ty(depth + 1)?;
                if self.eat_sym(',') {
                    return self.err("fixed-size lists (`list<T, N>`) are not supported in this slice");
                }
                self.sym('>')?;
                Ty::List(Box::new(t))
            }
            "option" => {
                self.sym('<')?;
                let t = self.ty(depth + 1)?;
                self.sym('>')?;
                Ty::Option(Box::new(t))
            }
            "result" => {
                if !self.eat_sym('<') {
                    return Ok(Ty::Result(None, None));
                }
                let ok = if self.kw("_") {
                    self.bump();
                    None
                } else {
                    Some(Box::new(self.ty(depth + 1)?))
                };
                let err = if self.eat_sym(',') {
                    if self.kw("_") {
                        self.bump();
                        None
                    } else {
                        Some(Box::new(self.ty(depth + 1)?))
                    }
                } else {
                    None
                };
                self.sym('>')?;
                Ty::Result(ok, err)
            }
            _ => {
                let n = name.strip_prefix('%').unwrap_or(&name).to_string();
                valid_name(&n).map_err(|m| {
                    let (line, col) = self.pos();
                    WitError { line, col, msg: m }
                })?;
                Ty::Named(n)
            }
        })
    }

    fn func(&mut self, name: String, interface: Option<String>) -> Result<Func, WitError> {
        if !self.kw("func") {
            return self.err(format!("expected `func` (only functions are supported here), found {}", show(self.peek())));
        }
        self.bump();
        self.sym('(')?;
        let mut params = Vec::new();
        while !self.eat_sym(')') {
            let p = self.ident()?;
            self.sym(':')?;
            let t = self.ty(0)?;
            if params.iter().any(|(n, _)| *n == p) {
                return self.err(format!("duplicate parameter `{p}`"));
            }
            params.push((p, t));
            if !self.eat_sym(',') {
                self.sym(')')?;
                break;
            }
        }
        let result = if *self.peek() == Tok::Arrow {
            self.bump();
            Some(self.ty(0)?)
        } else {
            None
        };
        self.sym(';')?;
        Ok(Func { name, params, result, interface })
    }

    fn type_item(&mut self, w: &mut Wit, kind: &str) -> Result<(), WitError> {
        let name = self.ident()?;
        if w.def(&name).is_some() {
            return self.err(format!("type `{name}` is declared twice"));
        }
        let def = match kind {
            "record" => {
                self.sym('{')?;
                let mut fs: Vec<(String, Ty)> = Vec::new();
                while !self.eat_sym('}') {
                    let f = self.ident()?;
                    self.sym(':')?;
                    let t = self.ty(0)?;
                    if fs.iter().any(|(n, _)| *n == f) {
                        return self.err(format!("duplicate field `{f}`"));
                    }
                    fs.push((f, t));
                    if !self.eat_sym(',') {
                        self.sym('}')?;
                        break;
                    }
                }
                if fs.is_empty() {
                    return self.err("a record needs at least one field");
                }
                TypeDef::Record(fs)
            }
            "variant" => {
                self.sym('{')?;
                let mut cs: Vec<(String, Option<Ty>)> = Vec::new();
                while !self.eat_sym('}') {
                    let c = self.ident()?;
                    let payload = if self.eat_sym('(') {
                        let t = self.ty(0)?;
                        self.sym(')')?;
                        Some(t)
                    } else {
                        None
                    };
                    if cs.iter().any(|(n, _)| *n == c) {
                        return self.err(format!("duplicate case `{c}`"));
                    }
                    cs.push((c, payload));
                    if !self.eat_sym(',') {
                        self.sym('}')?;
                        break;
                    }
                }
                if cs.is_empty() {
                    return self.err("a variant needs at least one case");
                }
                TypeDef::Variant(cs)
            }
            "enum" => {
                self.sym('{')?;
                let mut cs: Vec<String> = Vec::new();
                while !self.eat_sym('}') {
                    let c = self.ident()?;
                    if cs.contains(&c) {
                        return self.err(format!("duplicate case `{c}`"));
                    }
                    cs.push(c);
                    if !self.eat_sym(',') {
                        self.sym('}')?;
                        break;
                    }
                }
                if cs.is_empty() {
                    return self.err("an enum needs at least one case");
                }
                TypeDef::Enum(cs)
            }
            _ => {
                // `type name = T;`
                self.sym('=')?;
                let t = self.ty(0)?;
                self.sym(';')?;
                TypeDef::Alias(t)
            }
        };
        w.types.push((name, def));
        Ok(())
    }
}

/// `a-b-c` (lower case words and digits, a word starts with a letter); `%` escapes were stripped.
fn valid_name(n: &str) -> Result<(), String> {
    let ok = !n.is_empty()
        && n.len() <= 64
        && n.split('-').all(|w| !w.is_empty() && w.as_bytes()[0].is_ascii_lowercase() && w.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()));
    if ok {
        Ok(())
    } else {
        Err(format!("`{n}` is not a WIT name (lower-case kebab-case words, for example `parse-header`)"))
    }
}

/// Parse a WIT file. The functions in `exports` are those of the `world`'s `export` lines (an interface
/// by name or an inline `name: func(..);`); a file without a `world` exports every interface it declares.
pub fn parse(src: &str) -> Result<Wit, WitError> {
    let toks = lex(src)?;
    let mut p = Parser { toks, at: 0 };
    let mut w = Wit::default();
    let mut interfaces: Vec<Interface> = Vec::new();
    let mut world_exports: Option<Vec<Result<String, Func>>> = None;
    let mut items = 0usize;
    while *p.peek() != Tok::Eof {
        items += 1;
        if items > MAX_ITEMS {
            return p.err(format!("more than {MAX_ITEMS} top-level items"));
        }
        let Tok::Id(kw) = p.peek().clone() else {
            return p.err(format!("expected `interface`, `world` or `package`, found {}", show(p.peek())));
        };
        match kw.as_str() {
            "package" => {
                p.bump();
                let ns = p.ident()?;
                p.sym(':')?;
                let name = p.ident()?;
                // an optional `@1.2.3` (and anything up to the `;`) is skipped
                while !p.eat_sym(';') {
                    if *p.peek() == Tok::Eof {
                        return p.err("unterminated `package` line");
                    }
                    p.bump();
                }
                if w.package.is_some() {
                    return p.err("two `package` lines");
                }
                w.package = Some(format!("{ns}:{name}"));
            }
            "interface" => {
                p.bump();
                let name = p.ident()?;
                if interfaces.iter().any(|i| i.name == name) {
                    return p.err(format!("interface `{name}` is declared twice"));
                }
                p.sym('{')?;
                let mut funcs = Vec::new();
                while !p.eat_sym('}') {
                    let Tok::Id(k) = p.peek().clone() else {
                        return p.err(format!("expected a declaration, found {}", show(p.peek())));
                    };
                    if let Some(why) = unsupported(&k) {
                        return p.err(why);
                    }
                    items += 1;
                    if items > MAX_ITEMS {
                        return p.err(format!("more than {MAX_ITEMS} declarations"));
                    }
                    if matches!(k.as_str(), "record" | "variant" | "enum" | "type") {
                        p.bump();
                        p.type_item(&mut w, &k)?;
                    } else {
                        let fname = p.ident()?;
                        p.sym(':')?;
                        let f = p.func(fname, Some(name.clone()))?;
                        if funcs.iter().any(|g: &Func| g.name == f.name) {
                            return p.err(format!("function `{}` is declared twice in `{name}`", f.name));
                        }
                        funcs.push(f);
                    }
                }
                interfaces.push(Interface { name, funcs });
            }
            "world" => {
                p.bump();
                let _name = p.ident()?;
                if world_exports.is_some() {
                    return p.err("a capsule file has one `world`");
                }
                p.sym('{')?;
                let mut ex = Vec::new();
                while !p.eat_sym('}') {
                    if p.kw("export") {
                        p.bump();
                        let n = p.ident()?;
                        if p.eat_sym(':') {
                            ex.push(Err(p.func(n, None)?));
                        } else {
                            p.sym(';')?;
                            ex.push(Ok(n));
                        }
                    } else if let Tok::Id(k) = p.peek().clone() {
                        return p.err(unsupported(&k).map_or_else(|| format!("expected `export`, found `{k}`"), str::to_string));
                    } else {
                        return p.err(format!("expected `export`, found {}", show(p.peek())));
                    }
                }
                world_exports = Some(ex);
            }
            other => {
                return p.err(unsupported(other).map_or_else(|| format!("expected `interface`, `world` or `package`, found `{other}`"), str::to_string));
            }
        }
    }
    match world_exports {
        Some(ex) => {
            for e in ex {
                match e {
                    Ok(iname) => match interfaces.iter().find(|i| i.name == iname) {
                        Some(i) => w.exports.extend(i.funcs.iter().cloned()),
                        None => return Err(WitError { line: 1, col: 1, msg: format!("the world exports `{iname}`, which is not declared in this file") }),
                    },
                    Err(f) => w.exports.push(f),
                }
            }
        }
        None => {
            for i in &interfaces {
                w.exports.extend(i.funcs.iter().cloned());
            }
        }
    }
    // Duplicate export names would be ambiguous in the generated binding.
    let mut seen: HashMap<&str, ()> = HashMap::new();
    for f in &w.exports {
        if seen.insert(&f.name, ()).is_some() {
            return Err(WitError { line: 1, col: 1, msg: format!("two exported functions are named `{}`", f.name) });
        }
    }
    check_types(&w)?;
    if w.exports.is_empty() {
        return Err(WitError { line: 1, col: 1, msg: "the capsule exports no function".into() });
    }
    Ok(w)
}

fn check_types(w: &Wit) -> Result<(), WitError> {
    fn walk(w: &Wit, t: &Ty, path: &mut Vec<String>) -> Result<(), String> {
        match t {
            Ty::List(i) | Ty::Option(i) => walk(w, i, path),
            Ty::Result(a, b) => {
                for x in [a, b].into_iter().flatten() {
                    walk(w, x, path)?;
                }
                Ok(())
            }
            Ty::Named(n) => {
                if path.contains(n) {
                    return Err(format!("type `{n}` contains itself (recursive types are not supported)"));
                }
                if path.len() > MAX_DEPTH {
                    return Err(format!("types nested deeper than {MAX_DEPTH}"));
                }
                let Some(d) = w.def(n) else {
                    return Err(format!("unknown type `{n}`"));
                };
                path.push(n.clone());
                let r = match d {
                    TypeDef::Record(fs) => fs.iter().try_for_each(|(_, t)| walk(w, t, path)),
                    TypeDef::Variant(cs) => cs.iter().filter_map(|(_, t)| t.as_ref()).try_for_each(|t| walk(w, t, path)),
                    TypeDef::Enum(_) => Ok(()),
                    TypeDef::Alias(t) => walk(w, t, path),
                };
                path.pop();
                r
            }
            _ => Ok(()),
        }
    }
    let mk = |msg: String| WitError { line: 1, col: 1, msg };
    for (n, _) in &w.types {
        walk(w, &Ty::Named(n.clone()), &mut Vec::new()).map_err(mk)?;
    }
    for f in &w.exports {
        for (_, t) in &f.params {
            walk(w, t, &mut Vec::new()).map_err(mk)?;
        }
        if let Some(t) = &f.result {
            walk(w, t, &mut Vec::new()).map_err(mk)?;
        }
    }
    Ok(())
}
