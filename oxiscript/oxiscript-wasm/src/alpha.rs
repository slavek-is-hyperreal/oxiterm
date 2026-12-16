//! The alpha-equivalence oracle of slice S3 (spec 10.1): the body of every function compiled by the v2 pipeline,
//! compared with the body the v1 pipeline (byte peephole, `localalloc`) gives the same function.
//!
//! [`collect`] runs a closure with a recorder installed on the current thread; while it is installed [`crate::func`]
//! compiles every function a second time with the v1 pipeline and records a [`FnReport`]: are the instruction
//! sequences equal after a renaming of the local indices (a function from v1 locals to v2 locals that fixes the
//! parameters and preserves types), and how many instructions and declared locals each side has. Nothing here
//! changes what is emitted.

use std::cell::RefCell;
use wasm_encoder::Function;
use wasmparser::{BinaryReader, FunctionBody, Operator, ValType as PType};

/// How the v2 body relates to the v1 body of one function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
    /// the same instructions up to a renaming of the locals
    Equal,
    /// v2 has fewer instructions (the v1 peephole's round limit left some undone, or its rules ordered a residue)
    Shorter,
    /// v2 has more instructions than v1
    Longer,
    /// the same number of instructions, but not alpha-equivalent
    Different,
}

/// The comparison of one function.
#[derive(Clone, Debug)]
pub struct FnReport {
    pub name: String,
    pub relation: Relation,
    pub v1_instrs: usize,
    pub v2_instrs: usize,
    /// declared (non-parameter) locals
    pub v1_locals: usize,
    pub v2_locals: usize,
    /// declared locals by type (i32, i64, f32, f64) on each side
    pub v1_types: [usize; 4],
    pub v2_types: [usize; 4],
    /// the v1 byte peephole stopped at its four-round limit in this function
    pub v1_cap_hit: bool,
    /// the first instruction at which the sequences differ (for `Shorter`, `Longer`, `Different`)
    pub first_diff: Option<usize>,
    /// `Equal` bodies only: every `local.get` reads the same definition in both (the reaching definitions agree), so the
    /// data flow is identical, not only the instruction sequence; `None` when the body is too large to check
    pub same_flow: Option<bool>,
    /// why the function was emitted with no placement (empty: it was placed)
    pub fell_back: String,
    /// the instructions around the first difference, v1 then v2 (for the report)
    pub detail: String,
}

thread_local! {
    static SINK: RefCell<Option<Vec<FnReport>>> = const { RefCell::new(None) };
}

/// Run `f` with the recorder installed; returns its result and the reports of every function compiled meanwhile.
pub fn collect<T>(f: impl FnOnce() -> T) -> (T, Vec<FnReport>) {
    SINK.with(|s| *s.borrow_mut() = Some(Vec::new()));
    let r = f();
    let reports = SINK.with(|s| s.borrow_mut().take()).unwrap_or_default();
    (r, reports)
}

pub(crate) fn active() -> bool {
    SINK.with(|s| s.borrow().is_some())
}

pub(crate) fn record(r: FnReport) {
    SINK.with(|s| {
        if let Some(v) = s.borrow_mut().as_mut() {
            v.push(r);
        }
    });
}

#[derive(Clone, Copy, Debug)]
enum Ctl {
    None,
    Block,
    Loop,
    If,
    Else,
    End,
    Br(u32),
    BrIf(u32),
    /// `br_table` over these depths (index into `Decoded::tables`)
    Table(usize),
    Exit,
}

struct Decoded {
    ctl: Vec<Ctl>,
    tables: Vec<Vec<u32>>,
    ops: Vec<String>,
    /// per instruction: the local it names and which kind of access (`None` for any other instruction)
    locals: Vec<Option<(u8, u32)>>,
    declared: Vec<PType>,
}

fn decode(f: Function) -> Option<Decoded> {
    let raw = f.into_raw_body();
    let body = FunctionBody::new(BinaryReader::new(&raw, 0));
    let mut declared = Vec::new();
    for l in body.get_locals_reader().ok()? {
        let (n, t) = l.ok()?;
        for _ in 0..n {
            declared.push(t);
        }
    }
    let mut ops = Vec::new();
    let mut locals = Vec::new();
    let mut ctl = Vec::new();
    let mut tables: Vec<Vec<u32>> = Vec::new();
    let mut r = body.get_operators_reader().ok()?;
    while !r.eof() {
        let op = r.read().ok()?;
        ctl.push(match &op {
            Operator::Block { .. } => Ctl::Block,
            Operator::Loop { .. } => Ctl::Loop,
            Operator::If { .. } => Ctl::If,
            Operator::Else => Ctl::Else,
            Operator::End => Ctl::End,
            Operator::Br { relative_depth } => Ctl::Br(*relative_depth),
            Operator::BrIf { relative_depth } => Ctl::BrIf(*relative_depth),
            Operator::BrTable { targets } => {
                let mut t: Vec<u32> = targets.targets().filter_map(Result::ok).collect();
                t.push(targets.default());
                tables.push(t);
                Ctl::Table(tables.len() - 1)
            }
            Operator::Return | Operator::Unreachable => Ctl::Exit,
            _ => Ctl::None,
        });
        match op {
            Operator::LocalGet { local_index } => {
                ops.push("local.get".to_string());
                locals.push(Some((0, local_index)));
            }
            Operator::LocalSet { local_index } => {
                ops.push("local.set".to_string());
                locals.push(Some((1, local_index)));
            }
            Operator::LocalTee { local_index } => {
                ops.push("local.tee".to_string());
                locals.push(Some((2, local_index)));
            }
            other => {
                ops.push(format!("{other:?}"));
                locals.push(None);
            }
        }
    }
    Some(Decoded { ctl, tables, ops, locals, declared })
}

/// Compare the v1 and v2 bodies of one function (`nparams` parameters).
pub(crate) fn compare(name: &str, v1: Function, v2: Function, nparams: u32, v1_cap_hit: bool, fallback: &str) -> Option<FnReport> {
    let (a, b) = (decode(v1)?, decode(v2)?);
    if std::env::var("OXI_S3_DUMPFN").is_ok_and(|n| n == name) {
        let show = |d: &Decoded, tag: &str| {
            let mut out = String::new();
            for i in 0..d.ops.len() {
                match d.locals[i] {
                    Some((_, l)) => out.push_str(&format!("{i}: {} {l}\n", d.ops[i])),
                    None => out.push_str(&format!("{i}: {}\n", d.ops[i])),
                }
            }
            let _ = std::fs::write(format!("{}/dump-{tag}.txt", std::env::var("OXI_S3_DUMPDIR").unwrap_or_else(|_| ".".into())), out);
        };
        show(&a, "v1");
        show(&b, "v2");
    }
    let mut rep = FnReport {
        name: name.to_string(),
        relation: Relation::Equal,
        v1_instrs: a.ops.len(),
        v2_instrs: b.ops.len(),
        v1_locals: a.declared.len(),
        v2_locals: b.declared.len(),
        v1_types: hist(&a.declared),
        v2_types: hist(&b.declared),
        v1_cap_hit,
        first_diff: None,
        same_flow: None,
        fell_back: fallback.to_string(),
        detail: String::new(),
    };
    if a.ops.len() != b.ops.len() {
        rep.relation = if b.ops.len() < a.ops.len() { Relation::Shorter } else { Relation::Longer };
        rep.first_diff = a.ops.iter().zip(&b.ops).position(|(x, y)| x != y).or(Some(a.ops.len().min(b.ops.len())));
        rep.detail = detail(&a, &b, rep.first_diff.unwrap_or(0));
        return Some(rep);
    }
    // the instructions agree with every local index masked, and the local of each access has the same type; whether the
    // data flow agrees too is decided below by the reaching definitions
    let ty = |d: &Decoded, l: u32| -> Option<PType> { (l >= nparams).then(|| d.declared.get((l - nparams) as usize).copied()).flatten() };
    for i in 0..a.ops.len() {
        let ok = a.ops[i] == b.ops[i]
            && match (a.locals[i], b.locals[i]) {
                (Some((ka, la)), Some((kb, lb))) => {
                    ka == kb
                        && if la < nparams || lb < nparams {
                            la == lb
                        } else {
                            ty(&a, la) == ty(&b, lb)
                        }
                }
                (None, None) => true,
                _ => false,
            };
        if !ok {
            rep.relation = Relation::Different;
            rep.first_diff = Some(i);
            rep.detail = detail(&a, &b, i);
            return Some(rep);
        }
    }
    if a.ops.len() <= FLOW_LIMIT {
        let (ra, rb) = (reaching(&a, nparams), reaching(&b, nparams));
        let same = ra == rb;
        rep.same_flow = Some(same);
        if !same {
            let at = ra.iter().zip(&rb).position(|(x, y)| x != y).unwrap_or(0);
            rep.relation = Relation::Different;
            rep.first_diff = Some(at);
            rep.detail = format!("a read reaches different definitions: v1 {:?} v2 {:?}; {}", ra[at], rb[at], detail(&a, &b, at));
        }
    }
    Some(rep)
}

/// Bodies larger than this (instructions) are not checked for reaching definitions.
const FLOW_LIMIT: usize = 60_000;

const ENTRY: u32 = u32::MAX;
const ZERO: u32 = u32::MAX - 1;

type State = Option<Vec<Vec<u32>>>;

fn join(a: &mut State, b: &State) {
    match (a.as_mut(), b) {
        (_, None) => {}
        (None, Some(_)) => *a = b.clone(),
        (Some(x), Some(y)) => {
            for (p, q) in x.iter_mut().zip(y) {
                for d in q {
                    if let Err(i) = p.binary_search(d) {
                        p.insert(i, *d);
                    }
                }
            }
        }
    }
}

struct Flow<'a> {
    d: &'a Decoded,
    /// matching `else`/`end` of each `block`/`loop`/`if`, matching `end` of each `else`
    end: Vec<usize>,
    els: Vec<usize>,
    labels: Vec<State>,
    /// the definitions every `local.get` reads (indexed by instruction; empty elsewhere)
    reads: Vec<Vec<u32>>,
}

impl Flow<'_> {
    /// Run instructions `from..to` on `st`.
    fn run(&mut self, from: usize, to: usize, st: &mut State) {
        let mut i = from;
        while i < to {
            match self.d.ctl[i] {
                Ctl::None => {
                    if let (Some((k, l)), Some(s)) = (self.d.locals[i], st.as_mut()) {
                        match k {
                            0 => self.reads[i] = s[l as usize].clone(),
                            _ => s[l as usize] = vec![i as u32],
                        }
                    } else if let (Some((0, _)), None) = (self.d.locals[i], st.as_ref()) {
                        self.reads[i] = Vec::new();
                    }
                }
                Ctl::Block => {
                    let e = self.end[i];
                    self.labels.push(None);
                    self.run(i + 1, e, st);
                    let l = self.labels.pop().expect("pushed");
                    join(st, &l);
                    i = e;
                }
                Ctl::Loop => {
                    let e = self.end[i];
                    let mut entry = st.clone();
                    loop {
                        self.labels.push(None);
                        let mut s = entry.clone();
                        self.run(i + 1, e, &mut s);
                        let back = self.labels.pop().expect("pushed");
                        let mut next = entry.clone();
                        join(&mut next, &back);
                        if next == entry {
                            *st = s;
                            break;
                        }
                        entry = next;
                    }
                    i = e;
                }
                Ctl::If => {
                    let e = self.end[i];
                    let el = self.els[i];
                    let mut before = st.clone();
                    self.labels.push(None);
                    if el != usize::MAX {
                        let mut t = st.clone();
                        self.run(i + 1, el, &mut t);
                        let mut f = before.clone();
                        self.run(el + 1, e, &mut f);
                        join(&mut t, &f);
                        *st = t;
                    } else {
                        let mut t = st.clone();
                        self.run(i + 1, e, &mut t);
                        join(&mut before, &t);
                        *st = before;
                    }
                    let l = self.labels.pop().expect("pushed");
                    join(st, &l);
                    i = e;
                }
                Ctl::Else | Ctl::End => {}
                Ctl::Br(dp) => {
                    self.branch(dp, st);
                    *st = None;
                }
                Ctl::BrIf(dp) => self.branch(dp, st),
                Ctl::Table(t) => {
                    for dp in self.d.tables[t].clone() {
                        self.branch(dp, st);
                    }
                    *st = None;
                }
                Ctl::Exit => *st = None,
            }
            i += 1;
        }
    }

    fn branch(&mut self, depth: u32, st: &State) {
        let n = self.labels.len();
        if let Some(l) = n.checked_sub(1 + depth as usize) {
            let snapshot = st.clone();
            join(&mut self.labels[l], &snapshot);
        }
    }
}

/// The definitions each `local.get` reads: a sorted list of instruction indices of `set`/`tee`, `ENTRY` for a
/// parameter, `ZERO` for the zero a declared local starts with.
fn reaching(d: &Decoded, nparams: u32) -> Vec<Vec<u32>> {
    let n = d.ops.len();
    let (mut end, mut els) = (vec![usize::MAX; n], vec![usize::MAX; n]);
    let mut stack: Vec<usize> = Vec::new();
    for i in 0..n {
        match d.ctl[i] {
            Ctl::Block | Ctl::Loop | Ctl::If => stack.push(i),
            Ctl::Else => {
                if let Some(&o) = stack.last() {
                    els[o] = i;
                }
            }
            Ctl::End => {
                if let Some(o) = stack.pop() {
                    end[o] = i;
                }
            }
            _ => {}
        }
    }
    let total = nparams as usize + d.declared.len();
    let init: Vec<Vec<u32>> = (0..total).map(|l| vec![if (l as u32) < nparams { ENTRY } else { ZERO }]).collect();
    let mut fl = Flow { d, end, els, labels: Vec::new(), reads: vec![Vec::new(); n] };
    let mut st: State = Some(init);
    fl.run(0, n, &mut st);
    fl.reads
}

fn detail(a: &Decoded, b: &Decoded, at: usize) -> String {
    let show = |d: &Decoded| -> String {
        let lo = at.saturating_sub(3);
        let hi = (at + 4).min(d.ops.len());
        (lo..hi)
            .map(|i| match d.locals[i] {
                Some((_, l)) => format!("{} {l}", d.ops[i]),
                None => d.ops[i].clone(),
            })
            .collect::<Vec<_>>()
            .join("; ")
    };
    format!("v1 [{}] v2 [{}]", show(a), show(b))
}

fn hist(d: &[PType]) -> [usize; 4] {
    let mut h = [0; 4];
    for t in d {
        match t {
            PType::I32 => h[0] += 1,
            PType::I64 => h[1] += 1,
            PType::F32 => h[2] += 1,
            _ => h[3] += 1,
        }
    }
    h
}
