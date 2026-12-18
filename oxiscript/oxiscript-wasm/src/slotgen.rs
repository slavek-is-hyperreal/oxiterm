//! The v2 code generation pipeline of one function (stage 8.IR2 slice S3, spec 4.3-4.6): profile, placement, liveness,
//! slot assignment, emission, and the two checks that replace the byte peephole and `localalloc`.
//!
//! 1. **Profile.** The code generator runs once over the function in virtual locals (`Mode::Profile`): one per IR
//!    value, one per code-generator temporary per instruction. Nothing is emitted; the events (`local.get`,
//!    `local.set`, `local.tee`, constants, `drop`, barriers, block, arm and edge markers) are recorded.
//! 2. **Placement** ([`crate::place::plan`], opt >= 1): what each local is (rematerialised constant, alias, value on
//!    the operand stack, `tee`d value, dropped write, or a slot), and the events of the code that follows from it.
//! 3. **Liveness and slots** (`oxiscript_ir::liveness`, `oxiscript_ir::slots`): the values that still need a slot, from
//!    the events of the placed code, get one per slot class by colouring their live ranges.
//! 4. **Emission** (`Mode::Emit`): the generator runs again; every read and write goes through the placement
//!    ([`Body`]) and the slot map. The events this pass records must be the events the model predicted (otherwise the
//!    function is emitted with no placement at all, which is always correct and only costs instructions), and
//!    `slotcheck` validates the slot assignment against the events that were actually emitted.

use crate::body::{Act, Body, E};
use crate::cx::Cx;
use crate::func::{run_emitter, vt};
use crate::{Diagnostic, E_UNSUPPORTED};
use oxiscript_ir::layout::Layout;
use oxiscript_ir::liveness::{live_ranges, liveness, Ev, LiveBlock, LiveProg};
use oxiscript_ir::slotcheck::{slotcheck, SEv, SlotCheckInput};
use oxiscript_ir::slots::{assign_slots, SlotMap, CLASSES};
use oxiscript_ir::Func;
use wasm_encoder::{Function, ValType};

type R<T = ()> = Result<T, Diagnostic>;

fn class(t: ValType) -> u8 {
    match t {
        ValType::I32 => 0,
        ValType::I64 => 1,
        ValType::F32 => 2,
        _ => 3,
    }
}

const CLASS_TYPES: [ValType; CLASSES] = [ValType::I32, ValType::I64, ValType::F32, ValType::F64];

/// The programs the analyses and the checker run on, built from the events of placed code.
struct Prog {
    live: LiveProg,
    check: Vec<Vec<SEv>>,
    /// the value is read or written through a slot (not a parameter, not eliminated)
    need: Vec<bool>,
}

fn comparable(e: E) -> bool {
    !matches!(e, E::Const | E::Drop | E::Other)
}

/// Build the liveness program and the slotcheck program from a stream of events. `fixed`: values whose storage is
/// fixed (the function parameters). `tracked`: the virtual locals the liveness program lists (every IR value, and the
/// code generator's temporaries with a single write, see [`single_write_temps`]).
fn build(f: &Func, stream: &[E], fixed: &[bool], nvirt: usize, tracked: &[bool]) -> Prog {
    let own = f.values.len() as u32;
    let tr = |x: u32| x < own || tracked.get(x as usize).copied().unwrap_or(false);
    let mut need = vec![false; nvirt];
    for e in stream {
        if let E::Get(x) | E::Set(x, _) | E::Tee(x, _) = e {
            if !fixed[*x as usize] {
                need[*x as usize] = true;
            }
        }
    }
    let nb = f.blocks.len();
    let mut blocks: Vec<LiveBlock> = (0..nb)
        .map(|b| LiveBlock {
            succs: f.blocks[b].term.targets().iter().map(|t| t.block.0).collect(),
            ..LiveBlock::default()
        })
        .collect();
    let mut check: Vec<Vec<SEv>> = vec![Vec::new(); nb];
    let mut stack: Vec<usize> = Vec::new();
    let mut pending: Vec<u32> = Vec::new();
    for (pos, e) in stream.iter().enumerate() {
        let pos = pos as u32;
        let top = stack.last().copied();
        match *e {
            E::BlockBegin(b) => {
                let b = b as usize;
                blocks[b].start = pos;
                for p in &f.blocks[b].params {
                    if need[p.0 as usize] && tr(p.0) {
                        blocks[b].events.push((pos, Ev::Def(p.0)));
                    }
                }
                stack.push(b);
            }
            E::BlockEnd => {
                if let Some(b) = stack.pop() {
                    blocks[b].end = pos + 1;
                }
            }
            E::Get(x) => {
                if let Some(b) = top {
                    if need[x as usize] {
                        if tr(x) {
                            blocks[b].events.push((pos, Ev::Use(x)));
                        }
                        check[b].push(SEv::Use(x));
                    }
                }
            }
            E::Set(x, edge) | E::Tee(x, edge) => {
                if let Some(b) = top {
                    if need[x as usize] {
                        if edge {
                            pending.push(x);
                        } else {
                            if tr(x) {
                                blocks[b].events.push((pos, Ev::Def(x)));
                            }
                            check[b].push(SEv::Def(x));
                        }
                    }
                }
            }
            E::ArmBegin => {
                if let Some(b) = top {
                    check[b].push(SEv::ArmBegin);
                }
            }
            E::ArmEnd => {
                if let Some(b) = top {
                    check[b].push(SEv::ArmEnd);
                }
            }
            E::Edge(to) => {
                if let Some(b) = top {
                    blocks[b].events.push((pos, Ev::Edge(to)));
                    check[b].push(SEv::Edge { to, params: std::mem::take(&mut pending) });
                }
            }
            E::Const | E::Drop | E::Other => {}
        }
    }
    Prog { live: LiveProg { blocks, nvals: nvirt }, check, need }
}

/// The code generator's temporaries (virtual locals `own..nvirt`) that the stream writes exactly once: they are
/// single-definition values, so the (SSA) liveness analysis is exact for them.
fn single_write_temps(stream: &[E], own: usize, nvirt: usize) -> Vec<bool> {
    let mut writes = vec![0u32; nvirt];
    for e in stream {
        if let E::Set(x, _) | E::Tee(x, _) = e {
            let x = *x as usize;
            if x >= own && x < nvirt {
                writes[x] = writes[x].saturating_add(1);
            }
        }
    }
    writes.iter().map(|w| *w == 1).collect()
}

/// `ranges` (sorted, disjoint, half-open) united with the interval `iv`.
fn union_with(ranges: &[(u32, u32)], iv: (u32, u32)) -> Vec<(u32, u32)> {
    let mut all: Vec<(u32, u32)> = ranges.to_vec();
    all.push(iv);
    all.sort_unstable();
    let mut out: Vec<(u32, u32)> = Vec::with_capacity(all.len());
    for (a, b) in all {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

fn internal(f: &Func, msg: String) -> Diagnostic {
    Diagnostic::new(E_UNSUPPORTED, format!("internal error in slot assignment: {msg}"), Some(f.name.clone()))
}

/// `slotcheck` runs on every function in debug builds, in the differential harness and when `OXI_SLOTCHECK` is set to
/// anything but `0` (and not when it is `0`, which the compile-time measurements use).
fn check_slots() -> bool {
    match std::env::var("OXI_SLOTCHECK") {
        Ok(v) => v != "0",
        Err(_) => cfg!(any(debug_assertions, feature = "ir2-diff")),
    }
}

/// One attempt at emitting the function with the plan; `None` when the emitting pass did not follow the model.
fn attempt<'a>(
    cx: &mut Cx<'a>,
    f: &'a Func,
    lay: &Layout,
    vtypes: &[ValType],
    fixed: &[bool],
    plan: &crate::place::Plan,
) -> R<Option<(Function, usize)>> {
    let nvirt = vtypes.len();
    let own = f.values.len();
    let tracked = single_write_temps(&plan.stream, own, nvirt);
    let prog = build(f, &plan.stream, fixed, nvirt, &tracked);
    let l = liveness(&prog.live);
    let mut lr = live_ranges(&prog.live, &l);
    // the code generator's temporaries (one function-wide local each, written and read inside single instructions,
    // usually many times over) get the hull of their references as one interval, which is what v1's `localalloc` gave
    // them and keeps the analysis linear. A temporary with a single write is also in the liveness program and gets the
    // union of the hull and its live range: an IR value can be an `Alias` of such a temporary (rule D: the `conv` of a
    // constant writes a temporary that the result then aliases), and its reads then carry the temporary across blocks
    // and around loop back edges, where the hull alone ends too early (BA-IR2-07: a value defined after the last read
    // in a loop body took the slot, and the next iteration read that value). A temporary whose reads all follow its
    // write inside one instruction has a live range inside its hull, so the union is the hull and nothing changes.
    for v in own..nvirt {
        let mut refs = plan.stream.iter().enumerate().filter(|(_, e)| matches!(e, E::Get(x) | E::Set(x, _) | E::Tee(x, _) if *x as usize == v)).map(|(i, _)| i as u32);
        if let Some(first) = refs.next() {
            let last = refs.next_back().unwrap_or(first);
            let hull = (first, last + 2);
            lr.ranges[v] = if tracked[v] { union_with(&lr.ranges[v], hull) } else { vec![hull] };
        }
    }
    let classes: Vec<u8> = vtypes.iter().map(|t| class(*t)).collect();
    // the copies of the edges: a block parameter and the value an edge hands it (through its aliases)
    let root = |mut v: u32| {
        for _ in 0..64 {
            match plan.acts[v as usize] {
                Act::Alias(a) => v = a,
                _ => break,
            }
        }
        v
    };
    // what makes the hull enough for every other temporary: only a single-write local can be aliased (placement rule
    // D), so only a single-write temporary can carry a value out of the instruction that writes it
    for v in 0..nvirt {
        let r = root(v as u32) as usize;
        if r != v && r >= own && !tracked[r] && prog.need[r] {
            return Err(internal(f, format!("%{v} is an alias of the temporary %{r}, which is written more than once")));
        }
    }
    let mut hints: Vec<Vec<u32>> = vec![Vec::new(); nvirt];
    for b in &f.blocks {
        for t in b.term.targets() {
            for (a, p) in t.args.iter().zip(&f.blocks[t.block.0 as usize].params) {
                let (ra, rp) = (root(a.0), root(p.0));
                if ra != rp && prog.need[ra as usize] && prog.need[rp as usize] && classes[ra as usize] == classes[rp as usize] {
                    hints[rp as usize].push(ra);
                    hints[ra as usize].push(rp);
                }
            }
        }
    }
    let map: SlotMap = assign_slots(&lr, &prog.need, &classes, cx.opts.reuse_locals, f.values.len(), &hints);
    // the Wasm local of every virtual local: parameters keep theirs, then the slots by class
    let np = f.params.len() as u32;
    let mut base = [0u32; CLASSES];
    let mut total = 0;
    let mut locals: Vec<ValType> = Vec::new();
    for c in 0..CLASSES {
        base[c] = total;
        total += map.counts[c];
        locals.extend(std::iter::repeat_n(CLASS_TYPES[c], map.counts[c] as usize));
    }
    let mut wmap = vec![u32::MAX; nvirt];
    for (i, p) in f.params.iter().enumerate() {
        wmap[p.value.0 as usize] = i as u32;
    }
    for v in 0..nvirt {
        if let Some(s) = map.slot[v] {
            wmap[v] = np + base[classes[v] as usize] + s;
        }
    }
    let loc: Vec<u32> = (0..f.values.len() as u32).collect();
    let body = Body::emitting(f.params.len(), vtypes.to_vec(), wmap, locals, plan.acts.clone(), plan.tee_sites.clone(), f.values.len() as u32);
    let body = run_emitter(cx, f, lay, body, loc)?;
    if !body.consistent() {
        cx.fallback_reason = format!("the emitting pass could not carry out a decision ({})", body.why_broken);
        return Ok(None);
    }
    let want: Vec<&E> = plan.stream.iter().filter(|e| comparable(**e)).collect();
    let got: Vec<&E> = body.events().iter().filter(|e| comparable(**e)).collect();
    if want != got {
        let at = want.iter().zip(&got).position(|(a, b)| a != b).unwrap_or(want.len().min(got.len()));
        cx.fallback_reason = format!(
            "the events of the emitting pass differ from the model at {at} (model {} events, emitted {}): model {:?} emitted {:?}",
            want.len(),
            got.len(),
            want.get(at.saturating_sub(2)..(at + 3).min(want.len())),
            got.get(at.saturating_sub(2)..(at + 3).min(got.len()))
        );
        return Ok(None);
    }
    if check_slots() {
        let actual = build(f, body.events(), fixed, nvirt, &tracked);
        let r = slotcheck(&SlotCheckInput { blocks: &actual.check, slot: &map.slot, class: &classes, counts: map.counts });
        if let Err(e) = r {
            return Err(internal(f, format!("slotcheck: {e}")));
        }
    }
    let rec = cx.opts.record_origins;
    let (func, n, origins) = body.finish_emitted(&f.name, rec);
    cx.pending_origins = origins;
    Ok(Some((func, n)))
}

pub(crate) fn gen_v2<'a>(cx: &mut Cx<'a>, f: &'a Func, lay: &Layout) -> R<(Function, usize)> {
    cx.fallback_reason.clear();
    let nvals = f.values.len();
    let mut vtypes: Vec<ValType> = f.values.iter().map(|v| vt(&v.ty)).collect();
    // pass 1: the profile
    let loc: Vec<u32> = (0..nvals as u32).collect();
    let mut prof = run_emitter(cx, f, lay, Body::profile(f.params.len(), vtypes.clone()), loc)?;
    vtypes = prof.vtypes().to_vec();
    let events = prof.take_events();
    let nvirt = vtypes.len();
    let mut fixed = vec![false; nvirt];
    for p in &f.params {
        fixed[p.value.0 as usize] = true;
    }
    let unplaced = || crate::place::Plan {
        acts: vec![Act::Slot; nvirt],
        stream: events.clone(),
        rounds: 0,
        frozen: 0,
        tee_sites: std::collections::HashSet::default(),
    };
    if cx.opts.opt >= 1 {
        let plan = crate::place::plan(&events, &fixed, nvirt);
        cx.placement.rounds += u64::from(plan.rounds);
        cx.placement.frozen_locals += u64::from(plan.frozen);
        if plan.frozen as usize == nvirt && nvirt > 0 && std::env::var_os("OXI_S3_STRICT").is_some() {
            return Err(internal(f, "the placement rules did not converge (OXI_S3_STRICT)".to_string()));
        }
        if let Some(r) = attempt(cx, f, lay, &vtypes, &fixed, &plan)? {
            cx.placement.placed += 1;
            return Ok(r);
        }
        // the emitting pass did not follow the model: no placement for this function (always correct)
        cx.placement.fell_back += 1;
        if std::env::var_os("OXI_S3_STRICT").is_some() {
            return Err(internal(f, format!("placement fell back (OXI_S3_STRICT): {}", cx.fallback_reason)));
        }
    } else {
        cx.placement.not_placed += 1;
    }
    match attempt(cx, f, lay, &vtypes, &fixed, &unplaced())? {
        Some(r) => Ok(r),
        None => Err(internal(f, "the code generator's second pass differs from its first".to_string())),
    }
}
