//! Block layout for the structured-control-flow lowering ("Beyond Relooper", Ramsey 2022): reverse postorder,
//! dominators (Cooper-Harvey-Kennedy), loop headers, merge nodes, reducibility, and [`order`], the sequence in which
//! the code generator emits the blocks of a function. Moved here from `oxiscript-wasm` (stage 8.IR2 slice S2, spec
//! 4.2) so that the IR analyses and the code generator agree on the layout by construction: the code generator takes
//! its structure from [`layout`], [`brif_shape`] and [`SwitchPlan`], and checks the blocks it emits against [`order`].

use crate::{BlockId, Func, Target, Terminator};

pub const NONE: usize = usize::MAX;

/// Deepest nesting of the emitted structure the code generator accepts (`OXS-E0xxx` limit "control-flow nesting too deep").
pub const MAX_DEPTH: u32 = 300;

pub struct Cfg {
    /// Reachable blocks in reverse postorder.
    pub rpo: Vec<usize>,
    /// RPO number per block (`NONE` = unreachable).
    pub num: Vec<usize>,
    #[allow(dead_code)]
    pub idom: Vec<usize>,
    /// Dominator-tree children (reachable only).
    pub children: Vec<Vec<usize>>,
    /// Number of forward in-edges (edges counted individually).
    pub fwd_in: Vec<u32>,
    pub is_header: Vec<bool>,
    /// Blocks that must be branch-table targets (forced labels).
    pub forced: Vec<bool>,
    /// Size of the dominator subtree (including the block).
    pub subtree: Vec<u32>,
}

impl Cfg {
    pub fn is_merge(&self, b: usize) -> bool {
        self.fwd_in[b] >= 2 || self.forced[b]
    }
}

fn succs(t: &Terminator) -> Vec<usize> {
    t.targets().iter().map(|t| t.block.0 as usize).collect()
}

/// Analyse `f`; `Err(block label)` if the reachable CFG is irreducible.
pub fn analyze(f: &Func) -> Result<Cfg, String> {
    let n = f.blocks.len();
    // iterative DFS for postorder
    let mut state = vec![0u8; n];
    let mut post: Vec<usize> = Vec::with_capacity(n);
    let mut stack: Vec<(usize, Vec<usize>, usize)> = Vec::new();
    state[0] = 1;
    stack.push((0, succs(&f.blocks[0].term), 0));
    while let Some((b, ss, i)) = stack.last_mut() {
        if *i < ss.len() {
            let s = ss[*i];
            *i += 1;
            if state[s] == 0 {
                state[s] = 1;
                let sv = succs(&f.blocks[s].term);
                stack.push((s, sv, 0));
            }
        } else {
            post.push(*b);
            stack.pop();
        }
    }
    let rpo: Vec<usize> = post.iter().rev().copied().collect();
    let mut num = vec![NONE; n];
    for (i, b) in rpo.iter().enumerate() {
        num[*b] = i;
    }
    // predecessors (reachable only)
    let mut preds: Vec<Vec<usize>> = vec![Vec::new(); n];
    for &b in &rpo {
        for s in succs(&f.blocks[b].term) {
            preds[s].push(b);
        }
    }
    // dominators (CHK) on RPO numbers
    let mut idom = vec![NONE; n];
    idom[0] = 0;
    let intersect = |idom: &Vec<usize>, mut a: usize, mut b: usize| -> usize {
        while a != b {
            while num[a] > num[b] {
                a = idom[a];
            }
            while num[b] > num[a] {
                b = idom[b];
            }
        }
        a
    };
    let mut changed = true;
    while changed {
        changed = false;
        for &b in rpo.iter().skip(1) {
            let mut new = NONE;
            for &p in &preds[b] {
                if idom[p] == NONE {
                    continue;
                }
                new = if new == NONE { p } else { intersect(&idom, p, new) };
            }
            if new != idom[b] {
                idom[b] = new;
                changed = true;
            }
        }
    }
    let mut children = vec![Vec::new(); n];
    for &b in rpo.iter().skip(1) {
        children[idom[b]].push(b);
    }
    // tin/tout over the dominator tree + subtree sizes (iterative)
    let mut tin = vec![0usize; n];
    let mut tout = vec![0usize; n];
    let mut subtree = vec![1u32; n];
    let mut clock = 0usize;
    let mut st: Vec<(usize, usize)> = vec![(0, 0)];
    tin[0] = 0;
    while let Some((b, i)) = st.last().copied() {
        if i == 0 {
            tin[b] = clock;
            clock += 1;
        }
        if i < children[b].len() {
            st.last_mut().expect("nonempty").1 += 1;
            st.push((children[b][i], 0));
        } else {
            tout[b] = clock;
            st.pop();
            if let Some(&(parent, _)) = st.last() {
                subtree[parent] += subtree[b];
            }
        }
    }
    let dominates = |a: usize, b: usize| tin[a] <= tin[b] && tout[b] <= tout[a];
    let mut fwd_in = vec![0u32; n];
    let mut is_header = vec![false; n];
    for &u in &rpo {
        for v in succs(&f.blocks[u].term) {
            if num[u] < num[v] {
                fwd_in[v] += 1;
            } else if dominates(v, u) {
                is_header[v] = true;
            } else {
                return Err(f.blocks[v].label.clone());
            }
        }
    }
    Ok(Cfg {
        rpo,
        num,
        idom,
        children,
        fwd_in,
        is_header,
        forced: vec![false; n],
        subtree,
    })
}

/// How a `switch` is emitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchPlan {
    /// one `br_table` over `min..=max`
    Table { min: i64, max: i64 },
    /// a chain of comparisons
    Chain,
}

/// The plan of the `switch` terminator of a block (`None` for any other terminator). A `Table` forces its targets to
/// be labels, so [`layout`] marks them in [`Cfg::forced`].
fn plan_of(f: &Func, term: &Terminator) -> Option<SwitchPlan> {
    let Terminator::Switch { value, cases, default } = term else { return None };
    let wide = f.ty(*value).bits().unwrap_or(32) == 64;
    let no_args = default.args.is_empty() && cases.iter().all(|(_, t)| t.args.is_empty());
    if !wide && no_args && cases.len() >= 3 {
        let min = cases.iter().map(|c| c.0).min().unwrap_or(0);
        let max = cases.iter().map(|c| c.0).max().unwrap_or(0);
        let range = i128::from(max) - i128::from(min) + 1;
        if range <= 1024 && range <= 4 * cases.len() as i128 {
            return Some(SwitchPlan::Table { min, max });
        }
    }
    Some(SwitchPlan::Chain)
}

/// The control-flow analysis of a function and the switch plans, with the forced labels of the table plans marked.
pub struct Layout {
    pub cfg: Cfg,
    /// per block: the plan of its `switch` terminator
    pub plans: Vec<Option<SwitchPlan>>,
}

/// [`analyze`] and the switch plans; `Err(block label)` if the reachable CFG is irreducible.
pub fn layout(f: &Func) -> Result<Layout, String> {
    let mut cfg = analyze(f)?;
    let mut plans = vec![None; f.blocks.len()];
    for &bi in &cfg.rpo {
        let plan = plan_of(f, &f.blocks[bi].term);
        if matches!(plan, Some(SwitchPlan::Table { .. })) {
            if let Terminator::Switch { cases, default, .. } = &f.blocks[bi].term {
                for t in cases.iter().map(|c| &c.1).chain(std::iter::once(default)) {
                    cfg.forced[t.block.0 as usize] = true;
                }
            }
        }
        plans[bi] = plan;
    }
    Ok(Layout { cfg, plans })
}

impl Cfg {
    /// Is the edge `from -> t` emitted as a branch to a label (a loop back edge or a merge point)?
    pub fn is_label(&self, from: usize, t: usize) -> bool {
        self.num[t] <= self.num[from] || self.is_merge(t)
    }

    /// Is `z` plain straight-line code (so a linear chain can continue into it)?
    pub fn simple(&self, z: usize) -> bool {
        !self.is_header[z] && !self.children[z].iter().any(|c| self.is_merge(*c))
    }
}

/// How a conditional branch is emitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrIfShape {
    /// `br_if` to the `then` label, then the `else` edge follows
    BrIfThen,
    /// `br_if` (negated) to the `else` label, then the `then` edge follows
    BrIfElse,
    /// `if` with the `then` edge as its arm, then the `else` edge follows
    IfThen,
    /// `if` (negated condition) with the `else` edge as its arm, then the `then` edge follows
    IfElse,
}

/// The shape the code generator gives the `br_if` terminator of block `x`.
pub fn brif_shape(cfg: &Cfg, x: usize, then: &Target, els: &Target) -> BrIfShape {
    let (tb, eb) = (then.block.0 as usize, els.block.0 as usize);
    if cfg.is_label(x, tb) && then.args.is_empty() {
        return BrIfShape::BrIfThen;
    }
    if cfg.is_label(x, eb) && els.args.is_empty() {
        return BrIfShape::BrIfElse;
    }
    let size = |b: usize| if cfg.is_label(x, b) { 0 } else { cfg.subtree[b] };
    if size(tb) <= size(eb) {
        BrIfShape::IfThen
    } else {
        BrIfShape::IfElse
    }
}

/// The blocks in the order the code generator emits their instructions (each reachable block once).
///
/// Mirrors the structuring of `oxiscript-wasm` (`do_tree`, `node_body`, the arms of `if` and the switch cases): a block
/// is emitted when the walk reaches it, merge children of the dominator tree in reverse RPO number around their
/// predecessor, straight-line successors inline. `Err` if the structure nests deeper than [`MAX_DEPTH`].
pub fn order(f: &Func, l: &Layout) -> Result<Vec<BlockId>, String> {
    let mut w = Walk { f, l, out: Vec::with_capacity(f.blocks.len()), depth: 0 };
    w.do_tree(0)?;
    Ok(w.out)
}

struct Walk<'a> {
    f: &'a Func,
    l: &'a Layout,
    out: Vec<BlockId>,
    depth: u32,
}

impl Walk<'_> {
    fn too_deep(&self) -> String {
        format!("control-flow nesting deeper than {MAX_DEPTH} in `{}`", self.f.name)
    }

    fn do_tree(&mut self, x: usize) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.too_deep());
        }
        let r = self.do_tree_inner(x);
        self.depth -= 1;
        r
    }

    fn do_tree_inner(&mut self, mut x: usize) -> Result<(), String> {
        let cfg = &self.l.cfg;
        loop {
            let header = cfg.is_header[x];
            let mut ys: Vec<usize> = cfg.children[x].iter().copied().filter(|c| cfg.is_merge(*c)).collect();
            ys.sort_by_key(|y| std::cmp::Reverse(cfg.num[*y]));
            self.node_body(x)?;
            let mut next = None;
            for (k, &y) in ys.iter().enumerate().rev() {
                if k == 0 && !header {
                    next = Some(y);
                } else {
                    self.do_tree(y)?;
                }
            }
            match next {
                Some(y) => x = y,
                None => return Ok(()),
            }
        }
    }

    fn node_body(&mut self, x: usize) -> Result<(), String> {
        let mut cur = x;
        loop {
            self.out.push(BlockId(cur as u32));
            match self.term(cur)? {
                Some(z) if self.l.cfg.simple(z) => cur = z,
                Some(z) => return self.do_tree(z),
                None => return Ok(()),
            }
        }
    }

    /// The edge `from -> t`: the block to emit inline (neither a back edge nor a merge point).
    fn branch(&self, from: usize, t: &Target) -> Option<usize> {
        let tb = t.block.0 as usize;
        if self.l.cfg.num[tb] <= self.l.cfg.num[from] || self.l.cfg.is_merge(tb) {
            None
        } else {
            Some(tb)
        }
    }

    fn arm(&mut self, from: usize, t: &Target) -> Result<(), String> {
        match self.branch(from, t) {
            Some(z) => self.do_tree(z),
            None => Ok(()),
        }
    }

    fn term(&mut self, x: usize) -> Result<Option<usize>, String> {
        let f = self.f;
        match &f.blocks[x].term {
            Terminator::Br(t) => Ok(self.branch(x, t)),
            Terminator::BrIf { then, els, .. } => Ok(match brif_shape(&self.l.cfg, x, then, els) {
                BrIfShape::BrIfThen => self.branch(x, els),
                BrIfShape::BrIfElse => self.branch(x, then),
                BrIfShape::IfThen => {
                    self.arm(x, then)?;
                    self.branch(x, els)
                }
                BrIfShape::IfElse => {
                    self.arm(x, els)?;
                    self.branch(x, then)
                }
            }),
            Terminator::Switch { cases, default, .. } => {
                if matches!(self.l.plans[x], Some(SwitchPlan::Table { .. })) {
                    return Ok(None);
                }
                for (_, t) in cases {
                    let tb = t.block.0 as usize;
                    if !(self.l.cfg.is_label(x, tb) && t.args.is_empty()) {
                        self.arm(x, t)?;
                    }
                }
                Ok(self.branch(x, default))
            }
            _ => Ok(None),
        }
    }
}

/// Where the code of a block sits with respect to wasmi's region charging (stage 8.Perf.2e).
///
/// wasmi charges the whole static cost of a region (function body, `loop`, the then-part of an `if`, an `else`) when
/// the region is entered, executed or not, so code that follows an early exit in the same region is charged
/// without running ("tail", `docs/stages/8.2b/fuel-calibration.md` 5a). The structure the code generator gives a
/// function ([`order`]) decides which blocks share a region; inlining a callee into code that is not always reached
/// once its region is entered makes the program cost more fuel although it executes fewer operators.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FuelPos {
    /// Not emitted (unreachable).
    Unreached,
    /// Nothing before it in its region can leave the region: it runs whenever the region is entered.
    Head,
    /// In a loop region, after the loop test and nothing else (it runs on every iteration that passes the test; the
    /// test that ends the loop pays for it once more per run of the loop).
    AfterLoopTest,
    /// After some other conditional construct of its region.
    Guarded,
}

/// [`FuelPos`] of every block, replaying the structure of [`order`].
pub fn fuel_positions(f: &Func, l: &Layout) -> Vec<FuelPos> {
    let mut w = FuelWalk { f, l, pos: vec![FuelPos::Unreached; f.blocks.len()], reg: Region { guards: 0, is_loop: false, header_test: false }, depth: 0 };
    w.do_tree(0);
    w.pos
}

#[derive(Clone, Copy)]
struct Region {
    /// Conditional constructs emitted so far in this region (each makes what follows possibly unreached).
    guards: u32,
    is_loop: bool,
    /// The only guard so far is the terminator of the loop header.
    header_test: bool,
}

struct FuelWalk<'a> {
    f: &'a Func,
    l: &'a Layout,
    pos: Vec<FuelPos>,
    reg: Region,
    depth: u32,
}

impl FuelWalk<'_> {
    fn do_tree(&mut self, x: usize) {
        self.depth += 1;
        if self.depth <= MAX_DEPTH {
            let cfg = &self.l.cfg;
            let header = cfg.is_header[x];
            let saved = self.reg;
            if header {
                self.reg = Region { guards: 0, is_loop: true, header_test: false };
            }
            self.do_tree_inner(x);
            if header {
                self.reg = saved;
                // what follows a nested loop is reached when the loop ends normally; a `ret` inside skips it
                self.reg.guards += 1;
            }
        } else {
            // too deep: [`order`] refuses such a function; mark the rest guarded
            self.reg.guards += 1;
        }
        self.depth -= 1;
    }

    fn do_tree_inner(&mut self, mut x: usize) {
        let cfg = &self.l.cfg;
        loop {
            let header = cfg.is_header[x];
            let mut ys: Vec<usize> = cfg.children[x].iter().copied().filter(|c| cfg.is_merge(*c)).collect();
            ys.sort_by_key(|y| std::cmp::Reverse(cfg.num[*y]));
            self.node_body(x, header);
            let mut next = None;
            for (k, &y) in ys.iter().enumerate().rev() {
                if k == 0 && !header {
                    next = Some(y);
                } else {
                    self.do_tree(y);
                }
            }
            match next {
                Some(y) => x = y,
                None => return,
            }
        }
    }

    fn node_body(&mut self, x: usize, header: bool) {
        let mut cur = x;
        loop {
            self.pos[cur] = if self.reg.guards == 0 {
                FuelPos::Head
            } else if self.reg.is_loop && self.reg.guards == 1 && self.reg.header_test {
                FuelPos::AfterLoopTest
            } else {
                FuelPos::Guarded
            };
            let next = self.term(cur, header && cur == x);
            match next {
                Some(z) if self.l.cfg.simple(z) => cur = z,
                Some(z) => return self.do_tree(z),
                None => return,
            }
        }
    }

    fn branch(&self, from: usize, t: &Target) -> Option<usize> {
        let tb = t.block.0 as usize;
        if self.l.cfg.num[tb] <= self.l.cfg.num[from] || self.l.cfg.is_merge(tb) {
            None
        } else {
            Some(tb)
        }
    }

    fn arm(&mut self, from: usize, t: &Target) {
        if let Some(z) = self.branch(from, t) {
            let saved = self.reg;
            self.reg = Region { guards: 0, is_loop: false, header_test: false };
            self.do_tree(z);
            self.reg = saved;
        }
    }

    fn guard(&mut self, header_term: bool) {
        self.reg.guards += 1;
        if header_term && self.reg.is_loop && self.reg.guards == 1 {
            self.reg.header_test = true;
        }
    }

    fn term(&mut self, x: usize, header_term: bool) -> Option<usize> {
        match &self.f.blocks[x].term {
            Terminator::Br(t) => self.branch(x, t),
            Terminator::BrIf { then, els, .. } => match brif_shape(&self.l.cfg, x, then, els) {
                BrIfShape::BrIfThen => {
                    self.guard(header_term);
                    self.branch(x, els)
                }
                BrIfShape::BrIfElse => {
                    self.guard(header_term);
                    self.branch(x, then)
                }
                BrIfShape::IfThen => {
                    self.arm(x, then);
                    self.guard(header_term);
                    self.branch(x, els)
                }
                BrIfShape::IfElse => {
                    self.arm(x, els);
                    self.guard(header_term);
                    self.branch(x, then)
                }
            },
            Terminator::Switch { cases, default, .. } => {
                if matches!(self.l.plans[x], Some(SwitchPlan::Table { .. })) {
                    self.guard(false);
                    return None;
                }
                for (_, t) in cases {
                    let tb = t.block.0 as usize;
                    if !(self.l.cfg.is_label(x, tb) && t.args.is_empty()) {
                        self.arm(x, t);
                    }
                }
                self.guard(false);
                self.branch(x, default)
            }
            _ => None,
        }
    }
}
