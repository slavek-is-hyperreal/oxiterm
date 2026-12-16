//! Liveness and live ranges (stage 8.IR2 slice S3, spec 4.2).
//!
//! The analysis runs on a [`LiveProg`]: per block an ordered list of definitions and uses of values, plus the
//! successor blocks. [`LiveProg::from_func`] builds it from an OxiIR function (block parameters are defined at the
//! start of their block, a branch argument is a use at the end of the predecessor, an instruction reads its operands
//! and then defines its results); a backend that knows finer events builds its own (the Wasm backend lists the
//! `local.get` / `local.set` events of its code generator, in emission order, with the code generator's temporaries as
//! extra values: spec 4.3 "codegen temporaries become pseudo-values with one-instruction ranges").
//!
//! * [`liveness`]: live-in and live-out sets in two passes over the CFG, no iteration to a fixpoint (Brandner,
//!   Boissinot, Darte, Dupont de Dinechin, Rastello, "Computing Liveness Sets for SSA-Form Programs", 2011): pass 1 in
//!   postorder over the CFG without its back edges, pass 2 adds, for every loop (outermost first), the values live
//!   into the loop header to every block of the loop. It needs a reducible CFG (V-CFG-3, checked by the verifier);
//!   for a CFG that is not reducible the sets are computed by plain iteration instead (never panics). Sets are sorted
//!   vectors (sparse and deterministic); the cost is `O(blocks x live values)`, the live set being bounded by the
//!   frame cap.
//! * [`live_ranges`]: the ranges of every value as sorted, disjoint, half-open intervals of positions: the union of
//!   the stretches in which it is live, holes included.
//!
//! Positions. An event at position `p` that defines `v` makes `v` live from `p + 1`; a use at `p` keeps `v` live up to
//! and including `p` (its interval ends at `p + 1`). So a value whose last use is at `p` and a value defined at `p`
//! do not overlap and may share a slot: the operation reads before it writes. A definition that is never used still
//! owns the single position `p + 1` (a write must not clobber a value that is live across it).

use crate::{BlockId, Func, Terminator};

/// One event of a block: the definition or a use of a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ev {
    Def(u32),
    Use(u32),
    /// control leaves for this block here: everything live into it is live at this position. A program whose blocks
    /// mark their edges this way (the Wasm backend: the code of a successor may be emitted inside an `if` arm of its
    /// predecessor, so "the end of the block" is not where the value is needed) needs nothing at the end of its blocks;
    /// a program without such events is live-out at the end (the IR function).
    Edge(u32),
}

/// A block of a [`LiveProg`].
#[derive(Clone, Debug, Default)]
pub struct LiveBlock {
    /// the events in execution order, with their positions (non-decreasing)
    pub events: Vec<(u32, Ev)>,
    /// first position of the block: values live into it are live from here
    pub start: u32,
    /// position after the block: values live out of it are live up to here (exclusive end of their interval)
    pub end: u32,
    pub succs: Vec<u32>,
}

/// The program liveness is computed on. Block 0 is the entry.
#[derive(Clone, Debug, Default)]
pub struct LiveProg {
    pub blocks: Vec<LiveBlock>,
    pub nvals: usize,
}

/// Live-in and live-out sets of the blocks (sorted, deduplicated value ids; empty for unreachable blocks).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Liveness {
    pub live_in: Vec<Vec<u32>>,
    pub live_out: Vec<Vec<u32>>,
}

/// The live ranges of all values: sorted, disjoint, half-open `[from, to)` intervals of positions.
#[derive(Clone, Debug, Default)]
pub struct LiveRanges {
    pub ranges: Vec<Vec<(u32, u32)>>,
}

impl LiveProg {
    /// The program of an OxiIR function. `order` is the layout order (`layout::order`): the blocks are numbered in it,
    /// one position per event and one more per block.
    pub fn from_func(f: &Func, order: &[BlockId]) -> LiveProg {
        let mut blocks = vec![LiveBlock::default(); f.blocks.len()];
        let mut p = 0u32;
        for b in order {
            let blk = &f.blocks[b.0 as usize];
            let lb = &mut blocks[b.0 as usize];
            lb.start = p;
            for q in &blk.params {
                lb.events.push((p, Ev::Def(q.0)));
            }
            for inst in &blk.insts {
                p += 1;
                for o in inst.op.operands() {
                    lb.events.push((p, Ev::Use(o.0)));
                }
                for r in &inst.results {
                    lb.events.push((p, Ev::Def(r.0)));
                }
            }
            p += 1;
            for o in term_uses(&blk.term) {
                lb.events.push((p, Ev::Use(o)));
            }
            lb.succs = blk.term.targets().iter().map(|t| t.block.0).collect();
            p += 1;
            lb.end = p;
            p += 1;
        }
        LiveProg { blocks, nvals: f.values.len() }
    }
}

fn term_uses(t: &Terminator) -> Vec<u32> {
    let mut v = Vec::new();
    match t {
        Terminator::Br(t) => v.extend(t.args.iter().map(|a| a.0)),
        Terminator::BrIf { cond, then, els } => {
            v.push(cond.0);
            v.extend(then.args.iter().map(|a| a.0));
            v.extend(els.args.iter().map(|a| a.0));
        }
        Terminator::Switch { value, cases, default } => {
            v.push(value.0);
            for (_, t) in cases {
                v.extend(t.args.iter().map(|a| a.0));
            }
            v.extend(default.args.iter().map(|a| a.0));
        }
        Terminator::Ret(vs) => v.extend(vs.iter().map(|a| a.0)),
        Terminator::Trap(_) => {}
        other => v.extend(other.operands().iter().map(|a| a.0)),
    }
    v
}

fn union_into(dst: &mut Vec<u32>, src: &[u32]) {
    if src.is_empty() {
        return;
    }
    if dst.is_empty() {
        dst.extend_from_slice(src);
        return;
    }
    let mut out = Vec::with_capacity(dst.len() + src.len());
    let (mut i, mut j) = (0, 0);
    while i < dst.len() && j < src.len() {
        match dst[i].cmp(&src[j]) {
            std::cmp::Ordering::Less => {
                out.push(dst[i]);
                i += 1;
            }
            std::cmp::Ordering::Greater => {
                out.push(src[j]);
                j += 1;
            }
            std::cmp::Ordering::Equal => {
                out.push(dst[i]);
                i += 1;
                j += 1;
            }
        }
    }
    out.extend_from_slice(&dst[i..]);
    out.extend_from_slice(&src[j..]);
    *dst = out;
}

fn minus(a: &[u32], b: &[u32]) -> Vec<u32> {
    // b is sorted
    a.iter().copied().filter(|x| b.binary_search(x).is_err()).collect()
}

/// Per block: values used before any definition in the block (upward-exposed uses) and values defined in it.
fn summaries(p: &LiveProg) -> (Vec<Vec<u32>>, Vec<Vec<u32>>) {
    let mut gen = Vec::with_capacity(p.blocks.len());
    let mut kill = Vec::with_capacity(p.blocks.len());
    // `stamp[v] == block + 1` while `v` is defined in the block being scanned
    let mut stamp: Vec<u32> = vec![0; p.nvals];
    for (bi, b) in p.blocks.iter().enumerate() {
        let mark = bi as u32 + 1;
        let mut defined: Vec<u32> = Vec::new();
        let mut g: Vec<u32> = Vec::new();
        for (_, e) in &b.events {
            match *e {
                Ev::Edge(_) => {}
                Ev::Use(v) => {
                    if stamp[v as usize] != mark {
                        g.push(v);
                    }
                }
                Ev::Def(v) => {
                    if stamp[v as usize] != mark {
                        stamp[v as usize] = mark;
                        defined.push(v);
                    }
                }
            }
        }
        g.sort_unstable();
        g.dedup();
        defined.sort_unstable();
        gen.push(g);
        kill.push(defined);
    }
    (gen, kill)
}

/// Depth-first numbering from the entry: postorder, and which edges retreat (go to a block still on the stack).
struct Dfs {
    post: Vec<usize>,
    /// postorder number per block (`usize::MAX`: unreachable)
    pnum: Vec<usize>,
    /// edge `(from, to)` goes to a block still open on the DFS stack
    back: std::collections::HashSet<(usize, usize)>,
}

fn dfs(p: &LiveProg) -> Dfs {
    let n = p.blocks.len();
    let mut state = vec![0u8; n]; // 0 new, 1 on the stack, 2 done
    let mut post = Vec::new();
    let mut back = std::collections::HashSet::new();
    let mut pnum = vec![usize::MAX; n];
    if n == 0 {
        return Dfs { post, pnum, back };
    }
    let mut stack: Vec<(usize, usize)> = vec![(0, 0)];
    state[0] = 1;
    while let Some(&(b, i)) = stack.last() {
        if i < p.blocks[b].succs.len() {
            stack.last_mut().expect("nonempty").1 += 1;
            let s = p.blocks[b].succs[i] as usize;
            match state[s] {
                0 => {
                    state[s] = 1;
                    stack.push((s, 0));
                }
                1 => {
                    back.insert((b, s));
                }
                _ => {}
            }
        } else {
            state[b] = 2;
            pnum[b] = post.len();
            post.push(b);
            stack.pop();
        }
    }
    Dfs { post, pnum, back }
}

/// Does every back edge of the depth-first order go to a dominator of its source (the CFG is reducible)? Decided
/// without dominators: in a reducible graph the natural loop of a back edge `t -> h` (everything that reaches `t`
/// without passing `h`) contains no block outside the DFS subtree of `h`, equivalently every path from the entry to
/// a loop block passes `h`. Checked as: the loop body, found backwards from `t`, never reaches the entry.
fn reducible(p: &LiveProg, d: &Dfs, preds: &[Vec<usize>]) -> bool {
    for &(t, h) in &d.back {
        let mut seen = vec![false; p.blocks.len()];
        seen[h] = true;
        let mut st = vec![t];
        seen[t] = true;
        while let Some(x) = st.pop() {
            if x == 0 && h != 0 {
                return false;
            }
            for &q in &preds[x] {
                if d.pnum[q] != usize::MAX && !seen[q] {
                    seen[q] = true;
                    st.push(q);
                }
            }
        }
    }
    true
}

fn predecessors(p: &LiveProg, d: &Dfs) -> Vec<Vec<usize>> {
    let mut preds = vec![Vec::new(); p.blocks.len()];
    for &b in &d.post {
        for &s in &p.blocks[b].succs {
            preds[s as usize].push(b);
        }
    }
    preds
}

/// The textbook iteration to a fixpoint (reference for tests and debug checks; the compiler uses [`liveness`]).
pub fn liveness_iterative(p: &LiveProg) -> Liveness {
    let n = p.blocks.len();
    let (gen, kill) = summaries(p);
    let d = dfs(p);
    let mut live_in: Vec<Vec<u32>> = vec![Vec::new(); n];
    let mut live_out: Vec<Vec<u32>> = vec![Vec::new(); n];
    let mut changed = true;
    while changed {
        changed = false;
        for &b in &d.post {
            let mut out: Vec<u32> = Vec::new();
            for &s in &p.blocks[b].succs {
                union_into(&mut out, &live_in[s as usize]);
            }
            let mut inn = minus(&out, &kill[b]);
            union_into(&mut inn, &gen[b]);
            if out != live_out[b] || inn != live_in[b] {
                live_out[b] = out;
                live_in[b] = inn;
                changed = true;
            }
        }
    }
    Liveness { live_in, live_out }
}

/// Live-in and live-out sets of every block (spec 4.2).
pub fn liveness(p: &LiveProg) -> Liveness {
    let n = p.blocks.len();
    let (gen, kill) = summaries(p);
    let d = dfs(p);
    let preds = predecessors(p, &d);
    let mut live_in: Vec<Vec<u32>> = vec![Vec::new(); n];
    let mut live_out: Vec<Vec<u32>> = vec![Vec::new(); n];
    if !reducible(p, &d, &preds) {
        // not a CFG the two-pass algorithm is defined for: iterate (V-CFG-3 keeps the compiler off this path)
        let mut changed = true;
        while changed {
            changed = false;
            for &b in &d.post {
                let mut out: Vec<u32> = Vec::new();
                for &s in &p.blocks[b].succs {
                    union_into(&mut out, &live_in[s as usize]);
                }
                let mut inn = minus(&out, &kill[b]);
                union_into(&mut inn, &gen[b]);
                if out != live_out[b] || inn != live_in[b] {
                    live_out[b] = out;
                    live_in[b] = inn;
                    changed = true;
                }
            }
        }
        return Liveness { live_in, live_out };
    }
    // pass 1: successors before predecessors (postorder), back edges ignored
    for &b in &d.post {
        let mut out: Vec<u32> = Vec::new();
        for &s in &p.blocks[b].succs {
            if !d.back.contains(&(b, s as usize)) {
                union_into(&mut out, &live_in[s as usize]);
            }
        }
        let mut inn = minus(&out, &kill[b]);
        union_into(&mut inn, &gen[b]);
        live_out[b] = out;
        live_in[b] = inn;
    }
    // pass 2: loops from the outermost (the header with the largest postorder number) to the innermost
    let mut headers: Vec<usize> = d.back.iter().map(|&(_, h)| h).collect();
    headers.sort_by_key(|h| std::cmp::Reverse(d.pnum[*h]));
    headers.dedup();
    for h in headers {
        // the loop: the header and everything that reaches a back edge's source without passing the header
        let mut body = vec![false; n];
        body[h] = true;
        let mut st: Vec<usize> = Vec::new();
        for &(t, hh) in &d.back {
            if hh == h && !body[t] {
                body[t] = true;
                st.push(t);
            }
        }
        while let Some(x) = st.pop() {
            for &q in &preds[x] {
                if !body[q] {
                    body[q] = true;
                    st.push(q);
                }
            }
        }
        // the values live into the header that the header itself does not define
        let l = live_in[h].clone();
        for (b, inside) in body.iter().enumerate() {
            if *inside && d.pnum[b] != usize::MAX {
                union_into(&mut live_in[b], &l);
                union_into(&mut live_out[b], &l);
            }
        }
    }
    Liveness { live_in, live_out }
}

/// The live ranges of every value (spec 4.2): per block, walk the events backwards from the live-out set.
pub fn live_ranges(p: &LiveProg, l: &Liveness) -> LiveRanges {
    let mut ranges: Vec<Vec<(u32, u32)>> = vec![Vec::new(); p.nvals];
    // `open[v]`: the exclusive end of the interval being built backwards, while `v` is live
    let mut open: Vec<u32> = vec![u32::MAX; p.nvals];
    let mut touched: Vec<u32> = Vec::new();
    for (bi, b) in p.blocks.iter().enumerate() {
        if l.live_in[bi].is_empty() && l.live_out[bi].is_empty() && b.events.is_empty() {
            continue;
        }
        let marks_edges = b.events.iter().any(|(_, e)| matches!(e, Ev::Edge(_)));
        if !marks_edges {
            for &v in &l.live_out[bi] {
                open[v as usize] = b.end;
                touched.push(v);
            }
        }
        for &(pos, e) in b.events.iter().rev() {
            match e {
                Ev::Edge(s) => {
                    for &v in &l.live_in[s as usize] {
                        if open[v as usize] == u32::MAX {
                            open[v as usize] = pos + 1;
                            touched.push(v);
                        }
                    }
                }
                Ev::Use(v) => {
                    if open[v as usize] == u32::MAX {
                        open[v as usize] = pos + 1;
                        touched.push(v);
                    }
                }
                Ev::Def(v) => {
                    let end = open[v as usize];
                    if end == u32::MAX {
                        // written and never read: it still owns the position after its definition
                        ranges[v as usize].push((pos + 1, pos + 2));
                    } else {
                        ranges[v as usize].push((pos + 1, end.max(pos + 2)));
                        open[v as usize] = u32::MAX;
                    }
                }
            }
        }
        for v in touched.drain(..) {
            let end = open[v as usize];
            if end != u32::MAX {
                ranges[v as usize].push((b.start, end.max(b.start + 1)));
                open[v as usize] = u32::MAX;
            }
        }
    }
    for r in &mut ranges {
        r.sort_unstable();
        // merge touching or overlapping stretches
        let mut out: Vec<(u32, u32)> = Vec::with_capacity(r.len());
        for &(a, b) in r.iter() {
            match out.last_mut() {
                Some(last) if a <= last.1 => last.1 = last.1.max(b),
                _ => out.push((a, b)),
            }
        }
        *r = out;
    }
    LiveRanges { ranges }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blk(events: &[Ev], succs: &[u32], start: u32, end: u32) -> LiveBlock {
        LiveBlock { events: events.iter().enumerate().map(|(i, e)| (start + i as u32, *e)).collect(), start, end, succs: succs.to_vec() }
    }

    /// 0: def v0; 1 (loop header): use v0, def v1; 2: use v1, back to 1 / exit 3: use v0
    #[test]
    fn a_value_live_into_a_loop_is_live_in_every_block_of_the_loop() {
        let p = LiveProg {
            blocks: vec![
                blk(&[Ev::Def(0)], &[1], 0, 2),
                blk(&[Ev::Use(0), Ev::Def(1)], &[2, 3], 4, 7),
                blk(&[Ev::Use(1)], &[1], 8, 10),
                blk(&[Ev::Use(0)], &[], 12, 14),
            ],
            nvals: 2,
        };
        let l = liveness(&p);
        assert_eq!(l.live_in[1], vec![0]);
        assert_eq!(l.live_in[2], vec![0, 1], "v0 is live around the back edge, v1 comes from the header");
        assert_eq!(l.live_out[2], vec![0]);
        let r = live_ranges(&p, &l);
        assert_ne!(r.ranges[0].len(), 0);
        // v0 is live in blocks 0..=3 (it is used in the last one), as one interval from its definition
        assert_eq!(r.ranges[0].first().map(|x| x.0), Some(1));
    }

    #[test]
    fn an_irreducible_cfg_falls_back_to_iteration() {
        // 0 -> 1, 0 -> 2, 1 <-> 2: a loop with two entries
        let p = LiveProg {
            blocks: vec![
                blk(&[Ev::Def(0)], &[1, 2], 0, 2),
                blk(&[Ev::Use(0)], &[2], 4, 6),
                blk(&[Ev::Use(0)], &[1], 8, 10),
            ],
            nvals: 1,
        };
        let l = liveness(&p);
        assert_eq!(l.live_in[1], vec![0]);
        assert_eq!(l.live_in[2], vec![0]);
    }
}
