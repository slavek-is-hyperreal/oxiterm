//! The async effect (stage 8.4, step A2; `docs/stages/8.4a/async-spec.md` sections 4 and 6).
//!
//! * **Types.** `Pending<R>`, `Task<R>`, `Scope` and `TryScope<E>` are opaque classes of the implicit prelude;
//!   [`Checked::async_lang`] names them. A call of an `async` function has type `Pending<R>` (the body returns
//!   `R`); `FnSig::ret` and `IfaceMethod::ret` of an `async` declaration already say `Pending<R>`, and the flag
//!   `is_async` says why. The type of an async function *value* is `Fn(P, Pending<R>)`: `async (P) => R` and
//!   `(P) => Pending<R>` are one type (calling either gives a `Pending<R>`); a sync callback type `(P) => R`
//!   never accepts an async function (AS-3).
//! * **The effect** is written (`async`) and checked: `await` (and `select`) need an `async` function, method or
//!   arrow (`OXS-E0800`, with a machine-applicable fix); an `async` body that never awaits gets `OXS-W0800`.
//! * `scope` and `tryScope` are language-level names (like `range`): a user declaration of the same name shadows
//!   them. Their members `spawn` and `cancel` are builtin members of the opaque types.
//! * The affine and escape rules live in `affine.rs`.
use crate::calls::{Callee, MemberOut};
use crate::ty::*;
use crate::*;

/// The compiler-known async types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LangTy {
    Pending(Ty),
    Task(Ty),
    Scope,
    TryScope(Ty),
}

fn is_id_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

/// Start of `word` when the text before `pos` (whitespace skipped) ends with it as a whole word.
fn word_before(src: &str, pos: usize, word: &str) -> Option<usize> {
    let b = src.as_bytes();
    let mut i = pos.min(b.len());
    while i > 0 && b[i - 1].is_ascii_whitespace() {
        i -= 1;
    }
    if i >= word.len() && src.get(i - word.len()..i)? == word {
        let st = i - word.len();
        if st == 0 || !is_id_cont(b[st - 1]) {
            return Some(st);
        }
    }
    None
}

impl<'a> Checker<'a> {
    // ---- the prelude's async types -----------------------------------------------------------------

    fn prelude_def(&self, name: &str) -> Option<DefId> {
        match self.mods.get(self.prelude)?.top.get(name) {
            Some(Binding::Def(d)) => Some(*d),
            _ => None,
        }
    }

    pub(crate) fn lang(&mut self) -> AsyncLang {
        if let Some(l) = self.lang_cache {
            return l;
        }
        let l = AsyncLang {
            pending: self.prelude_def("Pending"),
            task: self.prelude_def("Task"),
            scope: self.prelude_def("Scope"),
            try_scope: self.prelude_def("TryScope"),
        };
        if l.pending.is_some() {
            self.lang_cache = Some(l);
        }
        l
    }

    pub(crate) fn lang_def(&self, name: &str) -> Option<DefId> {
        if let Some(l) = self.lang_cache {
            return match name {
                "Pending" => l.pending,
                "Task" => l.task,
                "Scope" => l.scope,
                "TryScope" => l.try_scope,
                _ => None,
            };
        }
        self.prelude_def(name)
    }

    pub(crate) fn pending_of(&mut self, r: Ty) -> Ty {
        match self.lang_def("Pending") {
            Some(d) => self.tys.adt(d, &[r]),
            None => ERROR,
        }
    }

    pub(crate) fn task_of(&mut self, r: Ty) -> Ty {
        match self.lang_def("Task") {
            Some(d) => self.tys.adt(d, &[r]),
            None => ERROR,
        }
    }

    pub(crate) fn lang_kind(&self, t: Ty) -> Option<LangTy> {
        let TyKind::Adt(d, a) = self.tys.kind(t) else { return None };
        let d = *d;
        let first = a.first().copied().unwrap_or(ERROR);
        if Some(d) == self.lang_def("Pending") {
            Some(LangTy::Pending(first))
        } else if Some(d) == self.lang_def("Task") {
            Some(LangTy::Task(first))
        } else if Some(d) == self.lang_def("Scope") {
            Some(LangTy::Scope)
        } else if Some(d) == self.lang_def("TryScope") {
            Some(LangTy::TryScope(first))
        } else {
            None
        }
    }

    /// `R` of `Pending<R>`.
    pub(crate) fn unwrap_pending(&self, t: Ty) -> Option<Ty> {
        match self.lang_kind(t) {
            Some(LangTy::Pending(r)) => Some(r),
            _ => None,
        }
    }

    /// The result type of the body of a function: `R` for an `async` function whose call yields `Pending<R>`.
    pub(crate) fn body_ret_of(&self, sig: &FnSig) -> Ty {
        if sig.is_async {
            self.unwrap_pending(sig.ret).unwrap_or(sig.ret)
        } else {
            sig.ret
        }
    }

    /// `Pending` and `Task` are consumed exactly once (AS-8).
    pub(crate) fn is_affine_ty(&self, t: Ty) -> bool {
        matches!(self.lang_kind(t), Some(LangTy::Pending(_) | LangTy::Task(_)))
    }

    /// `Scope` and `TryScope` handles may be used freely inside their scope but never leave it.
    pub(crate) fn is_scoped_ty(&self, t: Ty) -> bool {
        matches!(self.lang_kind(t), Some(LangTy::Scope | LangTy::TryScope(_)))
    }

    /// Whether `t` is or contains a `Pending`, `Task`, `Scope` or `TryScope` (not looking inside function types).
    pub(crate) fn escapes_ty(&self, t: Ty) -> bool {
        let mut stack = vec![t];
        let mut seen = HashSet::new();
        while let Some(x) = stack.pop() {
            if !seen.insert(x) {
                continue;
            }
            if self.is_affine_ty(x) || self.is_scoped_ty(x) {
                return true;
            }
            match self.tys.kind(x) {
                TyKind::Array(e) | TyKind::Nullable(e) => stack.push(*e),
                TyKind::Adt(_, a) | TyKind::Variants(_, a, _) => stack.extend(a.iter().copied()),
                _ => {}
            }
        }
        false
    }

    /// Whether `t` is or contains a `Task`, `Scope` or `TryScope` (what may not leave a scope body).
    fn task_or_scope_in(&self, t: Ty) -> bool {
        let mut stack = vec![t];
        let mut seen = HashSet::new();
        while let Some(x) = stack.pop() {
            if !seen.insert(x) {
                continue;
            }
            if matches!(self.lang_kind(x), Some(LangTy::Task(_) | LangTy::Scope | LangTy::TryScope(_))) {
                return true;
            }
            match self.tys.kind(x) {
                TyKind::Array(e) | TyKind::Nullable(e) => stack.push(*e),
                TyKind::Adt(_, a) | TyKind::Variants(_, a, _) => stack.extend(a.iter().copied()),
                _ => {}
            }
        }
        false
    }

    // ---- where `async` is (or would be) written ----------------------------------------------------

    /// `(insertion point for `async`, the `async ` keyword)` of a declaration.
    pub(crate) fn async_marker_spans(&self, decl: &FnDecl, is_member: bool) -> (Option<Span>, Option<Span>) {
        let file = decl.name.span.file;
        let Some(src) = self.srcs.get(file.0 as usize) else { return (None, None) };
        let name_lo = decl.name.span.lo as usize;
        let head = if is_member { Some(name_lo) } else { word_before(src, name_lo, "function") };
        let Some(head) = head else { return (None, None) };
        let ins = Span::new(file, head as u32, head as u32);
        let kw = if decl.mods.is_async {
            word_before(src, head, "async").map(|s| Span::new(file, s as u32, head as u32))
        } else {
            None
        };
        (Some(ins), kw)
    }

    pub(crate) fn arrow_async_spans(&self, e: &Expr, a: &ArrowFn) -> (Option<Span>, Option<Span>) {
        let file = e.span.file;
        let lo = e.span.lo;
        let ins = Span::new(file, lo, lo);
        if !a.is_async {
            return (Some(ins), None);
        }
        let Some(src) = self.srcs.get(file.0 as usize) else { return (Some(ins), None) };
        let b = src.as_bytes();
        let mut hi = lo as usize + 5;
        while hi < b.len() && b[hi].is_ascii_whitespace() {
            hi += 1;
        }
        (Some(ins), Some(Span::new(file, lo, hi as u32)))
    }

    /// `OXS-W0800` for a finished `async` body that never awaited.
    pub(crate) fn warn_async_without_await(&mut self, c: &FnCtx, span: Span) {
        if !c.is_async || c.has_await || c.is_ctor {
            return;
        }
        let kind = if c.is_closure { "arrow function" } else { "function" };
        let name = if c.is_closure { String::new() } else { format!(" `{}`", c.name) };
        let detail = format!("this `async` {kind}{name} never awaits: it needs no `async`");
        let fix = c.async_kw.map(|kw| Fix::replace("remove `async`", kw, ""));
        self.err_fix("OXS-W0800", span, &[("detail", &detail)], fix);
    }

    // ---- await --------------------------------------------------------------------------------------

    /// An `await` (or a `select`) at `span`: is it allowed here? Marks the body as awaiting.
    pub(crate) fn note_await(&mut self, span: Span, what: &str) {
        let Some(ctx) = self.fnctx.last() else { return };
        let (defer, forbidden, is_async, reported, closure, ins) = (ctx.defer_depth > 0, ctx.await_forbidden, ctx.is_async, ctx.await_reported, ctx.is_closure, ctx.async_ins);
        if defer {
            let d = format!("`{what}` is not allowed in a `defer` body: it runs when its block is left (or when the task is cancelled) and cannot suspend");
            self.err("OXS-E0805", span, &[("detail", &d)]);
        } else if let Some(why) = forbidden {
            let d = format!("`{what}` is not allowed in {why}");
            self.err("OXS-E0805", span, &[("detail", &d)]);
        } else if self.default_depth == Some(self.fnctx.len()) {
            let d = format!("`{what}` is not allowed in a default parameter value");
            self.err("OXS-E0805", span, &[("detail", &d)]);
        } else if is_async {
            if let Some(c) = self.fnctx.last_mut() {
                c.has_await = true;
            }
        } else if !reported {
            if let Some(c) = self.fnctx.last_mut() {
                c.await_reported = true;
            }
            let kind = if closure { "arrow function" } else { "function" };
            let d = format!("`{what}` suspends the task, so the {kind} that contains it must be declared `async`");
            let fix = ins.map(|i| Fix::insert("declare it `async`", i, "async "));
            self.err_fix("OXS-E0800", span, &[("detail", &d)], fix);
        }
    }

    pub(crate) fn await_expr(&mut self, e: &'a Expr, inner: &'a Expr) -> Ty {
        self.note_await(e.span, "await");
        let t = self.expr(inner, None);
        match self.lang_kind(t) {
            Some(LangTy::Pending(r) | LangTy::Task(r)) => r,
            _ => {
                if t != ERROR && t != NEVER {
                    let s = self.show(t);
                    self.err("OXS-E0100", inner.span, &[("expected", "Pending<R> or Task<R> (the result of calling an `async` function, or of `spawn`)"), ("found", &s)]);
                }
                ERROR
            }
        }
    }

    /// `isolate f(args)` belongs to 8.4 proper: it parses, the checker refuses it.
    pub(crate) fn isolate_expr(&mut self, e: &'a Expr, inner: &'a Expr) -> Ty {
        self.err("OXS-E0900", e.span, &[("keyword", "isolate")]);
        let _ = inner;
        ERROR
    }

    // ---- statements ---------------------------------------------------------------------------------

    pub(crate) fn defer_stmt(&mut self, b: &'a Block) {
        if let Some(c) = self.fnctx.last_mut() {
            c.defer_depth += 1;
        }
        let saved = self.flow.clone();
        self.block(b);
        self.flow = saved;
        if let Some(c) = self.fnctx.last_mut() {
            c.defer_depth -= 1;
        }
    }

    pub(crate) fn select_stmt(&mut self, s: &'a Stmt, sel: &'a SelectStmt) {
        self.note_await(s.span, "select");
        let mut results = Vec::new();
        for arm in &sel.arms {
            let t = self.expr(&arm.awaited, None);
            let r = match self.lang_kind(t) {
                Some(LangTy::Pending(r) | LangTy::Task(r)) => r,
                _ => {
                    if t != ERROR && t != NEVER {
                        let sh = self.show(t);
                        self.err("OXS-E0100", arm.awaited.span, &[("expected", "Pending<R> or Task<R> (every `select` arm awaits one operation)"), ("found", &sh)]);
                    }
                    ERROR
                }
            };
            results.push(r);
        }
        let base = self.flow.clone();
        let mut ends = Vec::new();
        for (arm, r) in sel.arms.iter().zip(results) {
            self.flow = base.clone();
            self.push_scope();
            self.bind_pattern(&arm.binding, r, LocalKind::Const);
            for st in &arm.body {
                self.stmt(st);
            }
            self.pop_scope();
            ends.push(self.flow.clone());
        }
        if !ends.is_empty() {
            self.flow = self.join_all(ends);
        }
    }

    // ---- scope, tryScope, spawn, cancel -------------------------------------------------------------

    /// Members of the opaque async types; `None` when `d` is not one of them.
    pub(crate) fn lang_member(&mut self, d: DefId, args: &[Ty], name: &Ident) -> Option<MemberOut> {
        let which = if Some(d) == self.lang_def("Scope") {
            1
        } else if Some(d) == self.lang_def("TryScope") {
            2
        } else if Some(d) == self.lang_def("Task") {
            3
        } else if Some(d) == self.lang_def("Pending") {
            4
        } else {
            return None;
        };
        let _ = args;
        let in_defer = self.fnctx.last().is_some_and(|c| c.defer_depth > 0);
        match (which, name.name.as_str()) {
            (1 | 2, "spawn") => {
                if in_defer {
                    self.err("OXS-E0805", name.span, &[("detail", "`spawn` is not allowed in a `defer` body")]);
                }
                let u = self.bparams[0];
                let ut = self.tys.mk(TyKind::Param(u));
                let p = self.pending_of(ut);
                let r = self.task_of(ut);
                let b = if which == 1 { Builtin::ScopeSpawn } else { Builtin::TryScopeSpawn };
                Some(MemberOut::Callable(
                    Callee { tparams: vec![u], params: vec![p], defaults: vec![false], ret: r, def: None, owner_args: vec![], mutating: false, builtin: Some(b) },
                    Res::Builtin(b),
                ))
            }
            (3, "cancel") => {
                if in_defer {
                    self.err("OXS-E0805", name.span, &[("detail", "`cancel` is not allowed in a `defer` body")]);
                }
                Some(MemberOut::Callable(
                    Callee { tparams: vec![], params: vec![], defaults: vec![], ret: VOID, def: None, owner_args: vec![], mutating: false, builtin: Some(Builtin::TaskCancel) },
                    Res::Builtin(Builtin::TaskCancel),
                ))
            }
            _ => {
                let ty = self.show_def_ty(d);
                self.err("OXS-E0108", name.span, &[("name", &name.name), ("ty", &ty)]);
                Some(MemberOut::Err)
            }
        }
    }

    fn show_def_ty(&self, d: DefId) -> String {
        self.def_name(d).to_string()
    }

    /// After `s.spawn(p)` on a `TryScope<E>`: the child must return `Result<_, E>` with the same `E` (AS-30).
    pub(crate) fn check_try_spawn(&mut self, e: &Expr, obj: &Expr, solved: &[Ty]) {
        let ot = self.mods[self.cm].out.expr_ty.get(obj.id.0 as usize).copied().unwrap_or(ERROR);
        let Some(LangTy::TryScope(scope_e)) = self.lang_kind(ot) else { return };
        let Some(u) = solved.first().copied() else { return };
        if u == ERROR || scope_e == ERROR {
            return;
        }
        match self.result_parts(u) {
            Some((_, e2)) if e2 == scope_e || e2 == ERROR => {}
            Some((_, e2)) => {
                let (a, b) = (self.show(e2), self.show(scope_e));
                let d = format!("this child returns `Result<_, {a}>` but its scope is `TryScope<{b}>`: all children of a `tryScope` must fail with the same error type");
                self.err("OXS-E0808", e.span, &[("detail", &d)]);
            }
            None => {
                let (a, b) = (self.show(u), self.show(scope_e));
                let d = format!("this child returns `{a}`, but a child of `TryScope<{b}>` must return `Result<_, {b}>` (its first `Err` cancels the others)");
                self.err("OXS-E0808", e.span, &[("detail", &d)]);
            }
        }
    }

    /// `scope(async (s: Scope): R => { ... })` and `tryScope(async (s: TryScope<E>): Result<T, E> => { ... })`.
    pub(crate) fn scope_call(&mut self, e: &'a Expr, callee_e: &'a Expr, args: &'a [Expr], b: Builtin) -> Ty {
        self.set_res(callee_e.id, Res::Builtin(b));
        self.set_res(e.id, Res::Builtin(b));
        let name = if b == Builtin::Scope { "scope" } else { "tryScope" };
        if args.len() != 1 {
            self.err("OXS-E0107", e.span, &[("expected", "1"), ("found", &args.len().to_string())]);
            for a in args {
                self.expr(a, None);
            }
            return ERROR;
        }
        let a = &args[0];
        let t = self.expr(a, None);
        if t == ERROR || t == NEVER {
            return ERROR;
        }
        let want = if b == Builtin::Scope { "async (s: Scope) => R" } else { "async (s: TryScope<E>) => Result<T, E>" };
        let TyKind::Fn(ps, r) = self.tys.kind(t).clone() else {
            let sh = self.show(t);
            self.err("OXS-E0100", a.span, &[("expected", want), ("found", &sh)]);
            return ERROR;
        };
        let Some(res) = self.unwrap_pending(r) else {
            let sh = self.show(t);
            self.err("OXS-E0100", a.span, &[("expected", want), ("found", &format!("{sh} (the body of `{name}` must be `async`)"))]);
            return ERROR;
        };
        let param_ok = ps.len() == 1
            && match (b, self.lang_kind(ps[0])) {
                (Builtin::Scope, Some(LangTy::Scope)) | (Builtin::TryScope, Some(LangTy::TryScope(_))) => true,
                _ => ps[0] == ERROR,
            };
        if !param_ok {
            let sh = self.show(t);
            self.err("OXS-E0100", a.span, &[("expected", want), ("found", &sh)]);
            return ERROR;
        }
        if b == Builtin::TryScope {
            if let Some(LangTy::TryScope(scope_e)) = self.lang_kind(ps[0]) {
                match self.result_parts(res) {
                    Some((_, e2)) if e2 == scope_e || e2 == ERROR || scope_e == ERROR => {}
                    Some((_, e2)) => {
                        let (x, y) = (self.show(e2), self.show(scope_e));
                        let d = format!("the body of `tryScope` returns `Result<_, {x}>` but its handle is `TryScope<{y}>`: the error types must be the same");
                        self.err("OXS-E0808", a.span, &[("detail", &d)]);
                    }
                    None => {
                        let (x, y) = (self.show(res), self.show(scope_e));
                        let d = format!("the body of `tryScope` returns `{x}`, but it must return `Result<_, {y}>` (the `E` of its `TryScope<{y}>`)");
                        self.err("OXS-E0808", a.span, &[("detail", &d)]);
                    }
                }
            }
        }
        if self.task_or_scope_in(res) {
            let sh = self.show(res);
            let d = format!("the body of `{name}` returns `{sh}`, which holds a `Task` or scope handle: no task may outlive its scope");
            self.err("OXS-E0804", a.span, &[("detail", &d)]);
        }
        self.mods[self.cm].out.calls.insert(e.id, CallInfo::default());
        self.pending_of(res)
    }
}
