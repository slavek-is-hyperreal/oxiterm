//! Affine analysis of `Pending<R>` and `Task<R>` values (8.4 A2, AS-8) and the escape rules of structured
//! concurrency that need the control flow of a function body.
//!
//! A local whose type is `Pending<R>` or `Task<R>` must be **consumed exactly once on every path**: every use of
//! its name is a move (`await p`, `s.spawn(p)`, `t.cancel()`, passing it on, returning it). The pass runs once per
//! function body after the types are known, tracks each such local through the statements (branches are joined,
//! loops are walked twice so a move inside a loop is a use after move in the next iteration) and reports
//!
//! * `OXS-E0802` a local still live at a scope end, at a `return`, `break` or `continue`, or at a `?` that returns
//!   early (a live `Task` is **not** reported at a `?` exit: the scope cancels it, which is the point of
//!   "an early `?` must not wait for slow siblings", AS-28), a discarded `Pending`/`Task` value, and an overwritten
//!   live local;
//! * `OXS-E0803` a use of a local that was consumed already, on this or on some path;
//! * `OXS-E0804` a `Pending`/`Task` captured by a closure that is not `async` (it could run after the scope), and a
//!   `Scope`/`TryScope` handle captured by one.
//!
//! An `async` arrow that captures an affine local consumes it at the point where the arrow is created. The body of
//! every arrow is analysed as a function of its own. Values inside containers are not tracked (arrays and fields
//! cannot hold them at all, `OXS-E0804`).
use crate::async_ck::LangTy;
use crate::ty::*;
use crate::*;

/// Recursion cap of the walk (the checker itself refuses deeper programs with `OXS-E0113`).
const MAX_AFFINE_DEPTH: u32 = 100;
/// Work cap of the walk per function body (it is linear in the program, the cap is a backstop).
const MAX_AFFINE_VISITS: u32 = 1_000_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum St {
    Live,
    Moved,
    Maybe,
}

#[derive(Clone, Default)]
struct State {
    m: HashMap<LocalId, St>,
    dead: bool,
}

fn join(a: State, b: State) -> State {
    if a.dead {
        return b;
    }
    if b.dead {
        return a;
    }
    let mut m = HashMap::new();
    for (k, v) in &a.m {
        let w = b.m.get(k).copied();
        m.insert(*k, if w == Some(*v) { *v } else { St::Maybe });
    }
    for (k, v) in &b.m {
        if !a.m.contains_key(k) {
            m.insert(*k, if *v == St::Moved { St::Moved } else { St::Maybe });
        }
    }
    State { m, dead: false }
}

struct Frame {
    label: Option<String>,
    is_loop: bool,
    depth: usize,
    breaks: Vec<State>,
    conts: Vec<State>,
    /// Consumptions of locals declared outside this loop (checked against the state the loop head sees again).
    uses: Vec<(LocalId, Span)>,
}

struct Aff<'c, 'a> {
    ck: &'c mut Checker<'a>,
    st: State,
    scopes: Vec<Vec<LocalId>>,
    frames: Vec<Frame>,
    reported: HashSet<(LocalId, u32)>,
    depth: u32,
    /// Scope depth at which each tracked local was declared.
    decl_depth: HashMap<LocalId, usize>,
    /// Statements and expressions visited (the walk stops at [`MAX_AFFINE_VISITS`]).
    visits: u32,
}

impl<'a> Checker<'a> {
    /// The affine analysis of one function body (called after the body was type-checked).
    pub(crate) fn affine_check_fn(&mut self, decl: &'a FnDecl, _sig: &FnSig, first_local: usize, saw_affine: bool, diag_mark: usize) {
        let Some(body) = &decl.body else { return };
        // nothing to track (the common case: no `Pending` or `Task` anywhere in the body): no work at all.
        // A body that already has errors of its own is not analysed (its types may be poison).
        let any = saw_affine || self.mods[self.cm].out.locals[first_local.min(self.mods[self.cm].out.locals.len())..].iter().any(|l| self.is_scoped_ty(l.ty) || self.is_affine_ty(l.ty));
        if !any || self.diags[diag_mark.min(self.diags.len())..].iter().any(Diagnostic::is_error) {
            return;
        }
        let mut a = Aff { ck: self, st: State::default(), scopes: vec![Vec::new()], frames: Vec::new(), reported: HashSet::new(), depth: 0, decl_depth: HashMap::new(), visits: 0 };
        for p in &decl.params {
            a.declare_node(p.name.id);
        }
        a.stmts(&body.stmts);
        a.end_scope();
    }
}

/// A literal `true` condition.
fn is_true(e: &Expr) -> bool {
    matches!(&crate::expr::strip_paren(e).kind, ExprKind::Lit(l) if matches!(l.kind, LitKind::Bool(true)))
}

impl<'c, 'a> Aff<'c, 'a> {
    fn local_of(&self, e: &Expr) -> Option<LocalId> {
        match self.ck.mods[self.ck.cm].out.res.get(&e.id) {
            Some(Res::Local(l)) => Some(*l),
            _ => None,
        }
    }

    fn ty_of(&self, e: &Expr) -> Ty {
        self.ck.mods[self.ck.cm].out.expr_ty.get(e.id.0 as usize).copied().unwrap_or(ERROR)
    }

    fn declare_node(&mut self, id: NodeId) {
        if let Some(&l) = self.ck.mods[self.ck.cm].out.binding_local.get(&id) {
            self.declare(l);
        }
    }

    fn declare(&mut self, l: LocalId) {
        let ty = self.ck.mods[self.ck.cm].out.locals[l.0 as usize].ty;
        if self.ck.is_affine_ty(ty) {
            self.st.m.insert(l, St::Live);
            self.decl_depth.insert(l, self.scopes.len() - 1);
            if let Some(s) = self.scopes.last_mut() {
                s.push(l);
            }
        }
    }

    fn name_of(&self, l: LocalId) -> String {
        self.ck.mods[self.ck.cm].out.locals[l.0 as usize].name.clone()
    }

    fn kind_word(&self, l: LocalId) -> &'static str {
        let ty = self.ck.mods[self.ck.cm].out.locals[l.0 as usize].ty;
        if matches!(self.ck.lang_kind(ty), Some(LangTy::Task(_))) { "Task" } else { "Pending" }
    }

    fn consume(&mut self, l: LocalId, span: Span) {
        if self.st.dead {
            return;
        }
        if let Some(&d) = self.decl_depth.get(&l) {
            for f in self.frames.iter_mut().filter(|f| f.is_loop && d < f.depth) {
                f.uses.push((l, span));
            }
        }
        match self.st.m.get(&l).copied() {
            None => {}
            Some(St::Live) => {
                self.st.m.insert(l, St::Moved);
            }
            Some(s) => {
                if self.reported.insert((l, span.lo)) {
                    let (n, k) = (self.name_of(l), self.kind_word(l));
                    let when = if s == St::Moved { "was already consumed" } else { "may already have been consumed on some path (or in an earlier iteration of a loop)" };
                    let d = format!("`{n}` is a `{k}` and {when}: a `{k}` can be used only once");
                    self.ck.err("OXS-E0803", span, &[("detail", &d)]);
                }
                self.st.m.insert(l, St::Moved);
            }
        }
    }

    fn unconsumed(&mut self, l: LocalId, s: St, lenient_task: bool) {
        let is_task = self.kind_word(l) == "Task";
        if lenient_task && is_task {
            return;
        }
        if !self.reported.insert((l, u32::MAX)) {
            return;
        }
        let (n, k) = (self.name_of(l), self.kind_word(l));
        let span = self.ck.mods[self.ck.cm].out.locals[l.0 as usize].span;
        let on = if s == St::Maybe { "on some paths" } else { "on every path" };
        let how = if is_task {
            "`await` it or call `.cancel()` on it (a task still live at the end of its scope would be cancelled silently)"
        } else {
            "a call of an `async` function only builds it: `await` it, hand it to `s.spawn(...)`, or return it"
        };
        let d = format!("`{n}` is a `{k}` that is not consumed {on}: {how}");
        self.ck.err("OXS-E0802", span, &[("detail", &d)]);
    }

    /// Report every live local of the scopes from `depth` outwards-in.
    fn check_exit(&mut self, depth: usize, lenient_task: bool) {
        if self.st.dead {
            return;
        }
        let ls: Vec<LocalId> = self.scopes.iter().skip(depth).flatten().copied().collect();
        for l in ls {
            match self.st.m.get(&l).copied() {
                Some(s @ (St::Live | St::Maybe)) => self.unconsumed(l, s, lenient_task),
                _ => {}
            }
        }
    }

    fn end_scope(&mut self) {
        let d = self.scopes.len() - 1;
        self.check_exit(d, false);
        if let Some(ls) = self.scopes.pop() {
            for l in ls {
                self.st.m.remove(&l);
            }
        }
    }

    fn scoped<F: FnOnce(&mut Self)>(&mut self, f: F) {
        self.scopes.push(Vec::new());
        f(self);
        self.end_scope();
    }

    // ---- statements -----------------------------------------------------------------------------

    fn stmts(&mut self, ss: &'a [Stmt]) {
        for s in ss {
            if self.st.dead {
                break;
            }
            self.stmt(s);
        }
    }

    fn body_stmt(&mut self, s: &'a Stmt) {
        self.scoped(|a| a.stmt(s));
    }

    fn stmt(&mut self, s: &'a Stmt) {
        self.visits += 1;
        if self.depth > MAX_AFFINE_DEPTH || self.visits > MAX_AFFINE_VISITS {
            return;
        }
        self.depth += 1;
        self.stmt_inner(s);
        self.depth -= 1;
    }

    fn stmt_inner(&mut self, s: &'a Stmt) {
        match &s.kind {
            StmtKind::Empty | StmtKind::Item(_) => {}
            StmtKind::Var(v) => {
                if let Some(i) = &v.init {
                    self.expr(i);
                    if matches!(v.pattern.kind, PatternKind::Wildcard) && self.ck.is_affine_ty(self.ty_of(i)) {
                        self.discarded(i.span, self.ty_of(i));
                    }
                }
                match &v.pattern.kind {
                    PatternKind::Ident(id) => self.declare_node(id.id),
                    PatternKind::Wildcard | PatternKind::Object(_) => {}
                }
            }
            StmtKind::Expr(e) => {
                self.expr(e);
                let t = self.ty_of(e);
                if self.ck.is_affine_ty(t) && !matches!(crate::expr::strip_paren(e).kind, ExprKind::Assign { .. }) {
                    self.discarded(e.span, t);
                }
            }
            StmtKind::Block(b) => self.scoped(|a| a.stmts(&b.stmts)),
            StmtKind::Defer(b) => {
                let saved = self.st.clone();
                self.scoped(|a| a.stmts(&b.stmts));
                self.st = saved;
            }
            StmtKind::If { cond, then, els } => {
                self.expr(cond);
                let before = self.st.clone();
                self.body_stmt(then);
                let a = std::mem::replace(&mut self.st, before);
                if let Some(e) = els {
                    self.body_stmt(e);
                }
                let b = std::mem::take(&mut self.st);
                self.st = join(a, b);
            }
            StmtKind::While { cond, body } => self.looping(None, Some(cond), body, None, false, is_true(cond)),
            StmtKind::DoWhile { body, cond } => self.looping(None, Some(cond), body, None, true, is_true(cond)),
            StmtKind::For { init, cond, update, body, .. } => {
                self.scopes.push(Vec::new());
                if let Some(i) = init {
                    self.stmt(i);
                }
                self.looping(None, cond.as_ref(), body, update.as_ref(), false, cond.is_none());
                self.end_scope();
            }
            StmtKind::ForOf { iter, body, .. } => {
                self.expr(iter);
                self.looping(None, None, body, None, false, false);
            }
            StmtKind::Switch(sw) => {
                self.expr(&sw.scrutinee);
                let entry = self.st.clone();
                self.frames.push(Frame { label: None, is_loop: false, depth: self.scopes.len(), breaks: Vec::new(), conts: Vec::new(), uses: Vec::new() });
                let mut ends = Vec::new();
                for c in &sw.cases {
                    self.st = entry.clone();
                    self.scoped(|a| a.stmts(&c.body));
                    ends.push(self.st.clone());
                }
                let fr = self.frames.pop();
                ends.extend(fr.map(|f| f.breaks).unwrap_or_default());
                let info = self.ck.mods[self.ck.cm].out.switches.get(&s.id).cloned();
                if !info.is_some_and(|i| i.exhaustive || i.has_default) || sw.cases.is_empty() {
                    ends.push(entry);
                }
                self.st = ends.into_iter().reduce(join).unwrap_or_default();
            }
            StmtKind::Return(v) => {
                if let Some(e) = v {
                    self.expr(e);
                }
                self.check_exit(0, false);
                self.st.dead = true;
            }
            StmtKind::Break(l) => self.jump(l.as_ref(), true),
            StmtKind::Continue(l) => self.jump(l.as_ref(), false),
            StmtKind::Labeled { label, body } => {
                // a label on a loop names that loop; on anything else it names a block
                let lbl = Some(label.name.clone());
                match &body.kind {
                    StmtKind::While { cond, body: b } => self.looping(lbl, Some(cond), b, None, false, is_true(cond)),
                    StmtKind::DoWhile { body: b, cond } => self.looping(lbl, Some(cond), b, None, true, is_true(cond)),
                    StmtKind::ForOf { iter, body: b, .. } => {
                        self.expr(iter);
                        self.looping(lbl, None, b, None, false, false);
                    }
                    StmtKind::For { init, cond, update, body: b, .. } => {
                        self.scopes.push(Vec::new());
                        if let Some(i) = init {
                            self.stmt(i);
                        }
                        self.looping(lbl, cond.as_ref(), b, update.as_ref(), false, cond.is_none());
                        self.end_scope();
                    }
                    _ => {
                        self.frames.push(Frame { label: lbl, is_loop: false, depth: self.scopes.len(), breaks: Vec::new(), conts: Vec::new(), uses: Vec::new() });
                        self.stmt(body);
                        let fr = self.frames.pop();
                        let mut all = vec![std::mem::take(&mut self.st)];
                        all.extend(fr.map(|f| f.breaks).unwrap_or_default());
                        self.st = all.into_iter().reduce(join).unwrap_or_default();
                    }
                }
            }
            StmtKind::Select(sel) => {
                for arm in &sel.arms {
                    self.expr(&arm.awaited);
                }
                let base = self.st.clone();
                let mut ends = Vec::new();
                for arm in &sel.arms {
                    self.st = base.clone();
                    self.scoped(|a| {
                        if let PatternKind::Ident(id) = &arm.binding.kind {
                            a.declare_node(id.id);
                        }
                        a.stmts(&arm.body);
                    });
                    ends.push(self.st.clone());
                }
                self.st = ends.into_iter().reduce(join).unwrap_or(base);
            }
        }
    }

    fn discarded(&mut self, span: Span, t: Ty) {
        if self.st.dead {
            return;
        }
        let k = if matches!(self.ck.lang_kind(t), Some(LangTy::Task(_))) { "Task" } else { "Pending" };
        let d = if k == "Task" {
            "this `Task` handle is dropped: `await` it or call `.cancel()`; a task nobody waits for is cancelled when its scope ends".to_string()
        } else {
            "this `Pending` is dropped, so the `async` function was never run: a call of an `async` function only builds a `Pending`, add `await` (or hand it to `s.spawn(...)`)".to_string()
        };
        self.ck.err("OXS-E0802", span, &[("detail", &d)]);
    }

    fn jump(&mut self, label: Option<&Ident>, is_break: bool) {
        if self.st.dead {
            return;
        }
        let target = match label {
            Some(l) => self.frames.iter().rposition(|f| f.label.as_deref() == Some(l.name.as_str())),
            None => self.frames.iter().rposition(|f| if is_break { true } else { f.is_loop }),
        };
        let Some(i) = target else {
            self.st.dead = true;
            return;
        };
        let depth = self.frames[i].depth;
        self.check_exit(depth, false);
        let snap = self.st.clone();
        if is_break {
            self.frames[i].breaks.push(snap);
        } else {
            self.frames[i].conts.push(snap);
        }
        self.st.dead = true;
    }

    /// A loop. The body is walked **once**; what the next iteration sees is `join(entry, end of the body)`.
    /// A consumption of a local declared outside the loop that the head would see as consumed (or maybe
    /// consumed) again is a use after move in the next iteration (`OXS-E0803`). Linear in the loop size at any
    /// nesting depth. `infinite` is `while (true)` / `for (;;)`: only a `break` leaves such a loop.
    fn looping(&mut self, label: Option<String>, cond: Option<&'a Expr>, body: &'a Stmt, update: Option<&'a Expr>, post: bool, infinite: bool) {
        let entry = self.st.clone();
        let mut exits: Vec<State> = Vec::new();
        if !post {
            if let Some(c) = cond {
                self.expr(c);
            }
            if !infinite {
                exits.push(self.st.clone());
            }
        }
        self.frames.push(Frame { label, is_loop: true, depth: self.scopes.len(), breaks: Vec::new(), conts: Vec::new(), uses: Vec::new() });
        self.body_stmt(body);
        let Some(fr) = self.frames.pop() else { return };
        exits.extend(fr.breaks);
        let mut end = std::mem::take(&mut self.st);
        for c in fr.conts {
            end = join(end, c);
        }
        self.st = end;
        if let Some(u) = update {
            if !self.st.dead {
                self.expr(u);
            }
        }
        if post {
            if let Some(c) = cond {
                if !self.st.dead {
                    self.expr(c);
                }
            }
            if !infinite {
                exits.push(self.st.clone());
            }
        }
        let end = std::mem::take(&mut self.st);
        let reentry = join(entry, end);
        for (l, sp) in fr.uses {
            if matches!(reentry.m.get(&l), Some(St::Moved | St::Maybe)) && !reentry.dead && self.reported.insert((l, sp.lo)) {
                let (n, k) = (self.name_of(l), self.kind_word(l));
                let d = format!("`{n}` is a `{k}` that this loop consumes, so the next iteration would use it again: a `{k}` can be used only once (create it inside the loop, or leave the loop after using it)");
                self.ck.err("OXS-E0803", sp, &[("detail", &d)]);
            }
        }
        if !post && !infinite {
            // the head is reached again after the body: the loop may also exit from there
            exits.push(reentry);
        }
        self.st = exits.into_iter().reduce(join).unwrap_or(State { m: HashMap::new(), dead: true });
    }

    // ---- expressions ----------------------------------------------------------------------------

    fn exprs(&mut self, es: &'a [Expr]) {
        for e in es {
            self.expr(e);
        }
    }

    fn expr(&mut self, e: &'a Expr) {
        self.visits += 1;
        if self.st.dead || self.depth > MAX_AFFINE_DEPTH || self.visits > MAX_AFFINE_VISITS {
            return;
        }
        self.depth += 1;
        self.expr_inner(e);
        self.depth -= 1;
    }

    fn expr_inner(&mut self, e: &'a Expr) {
        match &e.kind {
            ExprKind::Lit(_) | ExprKind::This => {}
            ExprKind::Ident(_) => {
                if let Some(l) = self.local_of(e) {
                    self.consume(l, e.span);
                }
            }
            ExprKind::Template(parts) => {
                for p in parts {
                    if let TemplatePart::Expr(x) = p {
                        self.expr(x);
                    }
                }
            }
            ExprKind::Array(xs) => self.exprs(xs),
            ExprKind::Object(fs) => {
                for f in fs {
                    match &f.value {
                        Some(v) => self.expr(v),
                        None => {
                            if let Some(Res::Local(l)) = self.ck.mods[self.ck.cm].out.res.get(&f.name.id).copied() {
                                self.consume(l, f.name.span);
                            }
                        }
                    }
                }
            }
            ExprKind::Unary { expr, .. } | ExprKind::Paren(expr) | ExprKind::Cast { expr, .. } | ExprKind::Await(expr) | ExprKind::Isolate(expr) => self.expr(expr),
            ExprKind::Binary { op, lhs, rhs } => {
                self.expr(lhs);
                if matches!(op, BinOp::And | BinOp::Or | BinOp::Coalesce) {
                    let before = self.st.clone();
                    self.expr(rhs);
                    let after = std::mem::take(&mut self.st);
                    self.st = join(before, after);
                } else {
                    self.expr(rhs);
                }
            }
            ExprKind::Assign { op, target, value } => {
                self.expr(value);
                let t = crate::expr::strip_paren(target);
                if let (None, ExprKind::Ident(_)) = (op, &t.kind) {
                    if let Some(l) = self.local_of(t) {
                        if let Some(s) = self.st.m.get(&l).copied() {
                            if s != St::Moved {
                                self.unconsumed(l, s, false);
                            }
                            self.st.m.insert(l, St::Live);
                        }
                    }
                } else if !matches!(t.kind, ExprKind::Ident(_)) {
                    self.expr(target);
                }
            }
            ExprKind::Update { .. } => {}
            ExprKind::Call { callee, args, .. } => {
                self.expr(callee);
                self.exprs(args);
            }
            ExprKind::New { args, .. } => self.exprs(args),
            ExprKind::Member { obj, .. } => self.expr(obj),
            ExprKind::Index { obj, index, .. } => {
                self.expr(obj);
                self.expr(index);
            }
            ExprKind::Try(inner) => {
                self.expr(inner);
                if !self.st.dead {
                    let saved = self.st.clone();
                    self.check_exit(0, true);
                    self.st = saved;
                }
            }
            ExprKind::Cond { cond, then, els } => {
                self.expr(cond);
                let before = self.st.clone();
                self.expr(then);
                let a = std::mem::replace(&mut self.st, before);
                self.expr(els);
                let b = std::mem::take(&mut self.st);
                self.st = join(a, b);
            }
            ExprKind::Switch(sw) => {
                self.expr(&sw.scrutinee);
                let entry = self.st.clone();
                let mut ends = Vec::new();
                for arm in &sw.arms {
                    self.st = entry.clone();
                    self.expr(&arm.body);
                    ends.push(self.st.clone());
                }
                self.st = ends.into_iter().reduce(join).unwrap_or(entry);
            }
            ExprKind::Arrow(a) => self.arrow(e, a),
        }
    }

    fn arrow(&mut self, e: &'a Expr, a: &'a ArrowFn) {
        let caps: Vec<LocalId> = self.ck.mods[self.ck.cm].out.closures.get(&e.id).map(|c| c.captures.iter().map(|c| c.local).collect()).unwrap_or_default();
        for l in caps {
            let ty = self.ck.mods[self.ck.cm].out.locals[l.0 as usize].ty;
            if self.st.m.contains_key(&l) {
                if a.is_async {
                    self.consume(l, e.span);
                } else {
                    let (n, k) = (self.name_of(l), self.kind_word(l));
                    let d = format!("this closure captures `{n}`, a `{k}`, but is not `async`: a `{k}` can only move into an `async` closure that is awaited or spawned once");
                    self.ck.err("OXS-E0804", e.span, &[("detail", &d)]);
                    self.st.m.insert(l, St::Moved);
                }
            } else if self.ck.is_scoped_ty(ty) && !a.is_async {
                let n = self.name_of(l);
                let d = format!("this closure captures the scope handle `{n}` but is not `async`: a handle may only be used inside its scope, and a plain closure could run after it ended");
                self.ck.err("OXS-E0804", e.span, &[("detail", &d)]);
            }
        }
        // the body is a function of its own
        let saved_st = std::mem::take(&mut self.st);
        let saved_scopes = std::mem::replace(&mut self.scopes, vec![Vec::new()]);
        let saved_frames = std::mem::take(&mut self.frames);
        for p in &a.params {
            self.declare_node(p.name.id);
        }
        match &a.body {
            ArrowBody::Expr(x) => self.expr(x),
            ArrowBody::Block(b) => self.stmts(&b.stmts),
        }
        self.end_scope();
        self.st = saved_st;
        self.scopes = saved_scopes;
        self.frames = saved_frames;
    }
}
