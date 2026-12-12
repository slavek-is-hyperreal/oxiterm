//! Local reuse by liveness (stage 8.2b follow-up F1): the code generator gives every OxiIR value its own Wasm
//! local, the peephole (which relies on "written once" counts) runs on that form, and only then this pass maps
//! the remaining locals onto as few slots as their live ranges allow, per value type. The frame of a function
//! (`params + results + locals + operand stack`, the quantity `OXS-E0434` bounds) then follows the number of
//! *simultaneously live* values instead of the length of the function.
//!
//! The pass works on the bytes of the finished body:
//!
//! * the live range of a local is the hull `[first reference, last reference]` in code order. In structured Wasm
//!   control only moves forward in code order except along a loop's back edge, so a value defined at `s` and read
//!   at `g > s` is live nowhere outside `[s, g]` (the lowering emits a block after the blocks that dominate it, so
//!   a definition precedes every use in code order);
//! * a local that was set before a loop started and whose range reaches into the loop is live into the loop, so it
//!   is live around the back edge: its range is extended to the last branch back to that loop, and again for every
//!   loop that reaches (a back edge inside an inner loop keeps the whole inner loop live too: the loop-carried block
//!   parameters, the values defined outside a loop and read inside it, the value read at the top of a loop whose
//!   back edge sits in a nested one). The lexical
//!   end of the loop is not used: the lowering puts everything the loop header dominates, the code after the loop
//!   included, inside the `loop` frame, so a function of many sequential loops nests them all;
//! * a local whose first reference is a `local.get` (it would read the zero it was declared with), and every
//!   parameter, keep their own slot;
//! * two locals of one type share a slot only when their ranges are disjoint; slots are handed out lowest-first,
//!   so the output is deterministic. Locals that are never referenced get no slot.
//!
//! Nothing but the local indices of `local.get`/`set`/`tee` changes, so the operations that run, their order,
//! traps and results are the same; the declared locals shrink (fewer units for zeroing them at function entry).

use std::collections::{BTreeSet, BinaryHeap};
use std::cmp::Reverse;
use wasm_encoder::ValType;
use wasmparser::{BinaryReader, Operator, OperatorsReader};

/// Result of [`reuse`]: the rewritten instruction bytes and the declared (non-parameter) local types.
pub(crate) struct Allocated {
    pub code: Vec<u8>,
    pub locals: Vec<ValType>,
}

fn type_rank(t: ValType) -> usize {
    match t {
        ValType::I32 => 0,
        ValType::I64 => 1,
        ValType::F32 => 2,
        ValType::F64 => 3,
        _ => 4,
    }
}

fn encode_local(op: u8, n: u32, out: &mut Vec<u8>) {
    out.push(op);
    let mut v = n;
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            break;
        }
        out.push(b | 0x80);
    }
}

/// Record `pos` as a branch to the loop that label `depth` names (when it names a loop).
fn back_edge(ctl: &[Option<usize>], loops: &mut [(usize, usize)], depth: u32, pos: usize) {
    if let Some(Some(li)) = ctl.len().checked_sub(1 + depth as usize).and_then(|i| ctl.get(i)) {
        loops[*li].1 = pos;
    }
}

/// Map the locals of one body (instruction bytes without the trailing `end`) onto shared slots.
/// `None` when the body cannot be decoded (the caller keeps it as it is).
pub(crate) fn reuse(code: &[u8], nparams: u32, locals: &[ValType]) -> Option<Allocated> {
    #[derive(Clone, Copy)]
    enum Ref {
        Get(u32),
        Set(u32),
        Other,
    }
    let mut r = OperatorsReader::new(BinaryReader::new(code, 0));
    // (start byte, end byte, what) per operator; position = operator index
    let mut ops: Vec<(usize, usize, Ref)> = Vec::new();
    // control stack: index into `loops` of each open `loop` (None for other frames)
    let mut ctl: Vec<Option<usize>> = Vec::new();
    // (position of the `loop`, position of the last branch to it), in code order
    let mut loops: Vec<(usize, usize)> = Vec::new();
    while !r.eof() {
        let s = r.original_position();
        let op = r.read().ok()?;
        let e = r.original_position();
        let pos = ops.len();
        let k = match op {
            Operator::LocalGet { local_index } => Ref::Get(local_index),
            Operator::LocalSet { local_index } | Operator::LocalTee { local_index } => Ref::Set(local_index),
            Operator::Block { .. } | Operator::If { .. } | Operator::Try { .. } | Operator::TryTable { .. } => {
                ctl.push(None);
                Ref::Other
            }
            Operator::Loop { .. } => {
                ctl.push(Some(loops.len()));
                loops.push((pos, pos));
                Ref::Other
            }
            Operator::End => {
                ctl.pop();
                Ref::Other
            }
            Operator::Br { relative_depth } | Operator::BrIf { relative_depth } => {
                back_edge(&ctl, &mut loops, relative_depth, pos);
                Ref::Other
            }
            Operator::BrTable { ref targets } => {
                back_edge(&ctl, &mut loops, targets.default(), pos);
                for t in targets.targets() {
                    back_edge(&ctl, &mut loops, t.ok()?, pos);
                }
                Ref::Other
            }
            _ => Ref::Other,
        };
        ops.push((s as usize, e as usize, k));
    }
    if !ctl.is_empty() {
        return None;
    }
    let total = nparams as usize + locals.len();
    // per local: sorted reference positions, first set
    let mut refs: Vec<Vec<usize>> = vec![Vec::new(); total];
    let mut first_set = vec![usize::MAX; total];
    let mut first_is_get = vec![false; total];
    for (pos, (_, _, k)) in ops.iter().enumerate() {
        match *k {
            Ref::Get(x) | Ref::Set(x) => {
                let x = x as usize;
                if x >= total {
                    return None;
                }
                if refs[x].is_empty() {
                    first_is_get[x] = matches!(k, Ref::Get(_));
                }
                refs[x].push(pos);
                if matches!(k, Ref::Set(_)) && first_set[x] == usize::MAX {
                    first_set[x] = pos;
                }
            }
            Ref::Other => {}
        }
    }
    let last_pos = ops.len();
    // live range [lo, hi] per declared local; pinned = own slot
    let mut range: Vec<Option<(usize, usize, bool)>> = vec![None; locals.len()];
    for (li, slot) in range.iter_mut().enumerate() {
        let x = nparams as usize + li;
        let rs = &refs[x];
        let (Some(&lo), Some(&hi0)) = (rs.first(), rs.last()) else { continue };
        if first_is_get[x] {
            *slot = Some((0, last_pos, true));
            continue;
        }
        let mut hi = hi0;
        if first_set[x] != usize::MAX {
            // every loop that starts after the first set and inside the (growing) range: the value is live into it,
            // so it is live around its back edges, up to the last one
            let fs = first_set[x];
            let mut i = loops.partition_point(|l| l.0 <= fs);
            while i < loops.len() && loops[i].0 <= hi {
                hi = hi.max(loops[i].1);
                i += 1;
            }
        }
        *slot = Some((lo, hi, false));
    }
    // linear scan per type, lowest free slot first
    let mut order: Vec<usize> = (0..locals.len()).filter(|&i| range[i].is_some()).collect();
    order.sort_by_key(|&i| (range[i].map_or(0, |r| r.0), i));
    let mut slot_of = vec![u32::MAX; locals.len()];
    let mut slot_types: Vec<ValType> = Vec::new();
    let mut free: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); 5];
    let mut active: Vec<BinaryHeap<Reverse<(usize, usize)>>> = vec![BinaryHeap::new(); 5];
    for &li in &order {
        let (lo, hi, pinned) = range[li].expect("filtered");
        let ty = locals[li];
        let rank = type_rank(ty);
        while let Some(&Reverse((end, sl))) = active[rank].peek() {
            if end < lo {
                active[rank].pop();
                free[rank].insert(sl);
            } else {
                break;
            }
        }
        let sl = if pinned {
            slot_types.push(ty);
            slot_types.len() - 1
        } else if let Some(&s) = free[rank].iter().next() {
            free[rank].remove(&s);
            s
        } else {
            slot_types.push(ty);
            slot_types.len() - 1
        };
        if !pinned {
            active[rank].push(Reverse((hi, sl)));
        }
        slot_of[li] = sl as u32;
    }
    // final numbering: parameters, then slots grouped by type (i32, i64, f32, f64)
    let mut by_type: Vec<usize> = (0..slot_types.len()).collect();
    by_type.sort_by_key(|&s| (type_rank(slot_types[s]), s));
    let mut final_idx = vec![0u32; slot_types.len()];
    for (n, &s) in by_type.iter().enumerate() {
        final_idx[s] = nparams + n as u32;
    }
    let mut out = Vec::with_capacity(code.len());
    for (s, e, k) in &ops {
        match *k {
            Ref::Get(x) | Ref::Set(x) => {
                let nx = if x < nparams { x } else { final_idx[slot_of[(x - nparams) as usize] as usize] };
                let opcode = code[*s];
                debug_assert!(matches!(opcode, 0x20..=0x22));
                encode_local(opcode, nx, &mut out);
            }
            Ref::Other => out.extend_from_slice(&code[*s..*e]),
        }
    }
    Some(Allocated { code: out, locals: by_type.iter().map(|&s| slot_types[s]).collect() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(wat_src: &str) -> (Vec<u8>, u32, Vec<ValType>) {
        let wasm = wat::parse_str(wat_src).unwrap();
        for p in wasmparser::Parser::new(0).parse_all(&wasm) {
            if let wasmparser::Payload::CodeSectionEntry(b) = p.unwrap() {
                let mut locals = Vec::new();
                for l in b.get_locals_reader().unwrap() {
                    let (n, _) = l.unwrap();
                    for _ in 0..n {
                        locals.push(ValType::I32);
                    }
                }
                let r = b.get_binary_reader();
                let mut ops = b.get_operators_reader().unwrap();
                let start = ops.original_position() as usize;
                let mut end = start;
                while !ops.eof() {
                    end = ops.original_position() as usize;
                    ops.read().unwrap();
                }
                let _ = r;
                let all = &wasm[..];
                return (all[start..end].to_vec(), 0, locals);
            }
        }
        unreachable!()
    }

    #[test]
    fn a_value_read_early_in_a_loop_stays_live_around_the_back_edge() {
        // $k is set before the loop and read at the top of every iteration; the temporary in the tail of the body
        // must not share its slot
        let (code, np, locals) = body(
            "(module (func (result i32) (local i32 i32 i32)
               (local.set 0 (i32.const 7))
               (local.set 2 (i32.const 0))
               (loop $l
                 (if (i32.ge_s (local.get 2) (i32.const 3)) (then (return (local.get 0))))
                 (local.set 1 (i32.const 99))
                 (local.set 2 (i32.add (local.get 2) (i32.const 1)))
                 (br $l))
               (i32.const 0)))",
        );
        let a = reuse(&code, np, &locals).unwrap();
        let mut r = OperatorsReader::new(BinaryReader::new(&a.code, 0));
        let mut slots = Vec::new();
        while !r.eof() {
            if let Operator::LocalSet { local_index } = r.read().unwrap() {
                slots.push(local_index);
            }
        }
        // sets in order: k, i, tmp, i
        assert_eq!(slots.len(), 4, "{slots:?}");
        assert_ne!(slots[0], slots[2], "the temporary shares the slot of the value carried around the loop: {slots:?}");
    }

    #[test]
    fn a_back_edge_inside_an_inner_loop_keeps_the_whole_inner_loop_live() {
        // $k is read at the top of the outer loop; the only branch back to it sits in the inner loop's head, so the
        // inner body after that branch runs between the definition and the next read of $k
        let (code, np, locals) = body(
            "(module (func (result i32) (local i32 i32 i32)
               (local.set 0 (i32.const 7))
               (local.set 2 (i32.const 0))
               (loop $outer
                 (if (i32.ge_s (local.get 2) (i32.const 3)) (then (return (local.get 0))))
                 (local.set 1 (i32.const 0))
                 (loop $inner
                   (if (i32.ge_s (local.get 1) (i32.const 2))
                     (then (local.set 2 (i32.add (local.get 2) (i32.const 1))) (br $outer)))
                   (local.set 1 (i32.add (local.get 1) (i32.const 1)))
                   (br $inner)))
               (i32.const 0)))",
        );
        let a = reuse(&code, np, &locals).unwrap();
        let mut r = OperatorsReader::new(BinaryReader::new(&a.code, 0));
        let mut slots = Vec::new();
        while !r.eof() {
            if let Operator::LocalSet { local_index } = r.read().unwrap() {
                slots.push(local_index);
            }
        }
        // sets: k, i, j, i (back edge), j
        assert_ne!(slots[0], slots[2], "{slots:?}");
        assert_ne!(slots[0], slots[4], "{slots:?}");
    }
}
