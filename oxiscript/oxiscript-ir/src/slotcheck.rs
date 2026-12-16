//! `slotcheck`: translation validation of slot assignment (stage 8.IR2 slice S3, spec 4.6, rules S-1..S-3).
//!
//! Colouring is easy to get subtly wrong (a forgotten interference at a loop back edge, a parameter that clobbers a
//! live argument), so every assignment is checked after the fact by a checker that shares no code with the allocator
//! and does not use liveness: an abstract interpretation of the program in which every slot holds the name of the
//! value it contains (or `Unknown`/`Conflict`), in the style of the register-allocation checker of Cranelift's
//! `regalloc2` (Fitzgerald, "Static analysis of register allocation outputs"; the checker gives no false positives and
//! runs under fuzzing). A read must find the value the program says it reads; states join at block entries to a
//! fixpoint; the lattice of a slot has height 2 (a value, then `Conflict`), so with a worklist the work is
//! `O(blocks x slots x events)`, bounded because the number of slots is.
//!
//! It checks what the code generator *emits*: the input is the list of events of the final code in emission order, not
//! the intermediate form the allocator saw.

use std::collections::VecDeque;

/// What the code does to slots, in execution order within a block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SEv {
    /// writes the value to its slot (`local.set` / `local.tee`)
    Def(u32),
    /// reads the value from its slot
    Use(u32),
    /// an `if` arm starts: the arm leaves the block through an edge, a return or a trap, so what it does to the slots
    /// does not reach the code after it
    ArmBegin,
    ArmEnd,
    /// control leaves for block `to`; the listed parameters of `to` are written first (after every argument was read:
    /// the stack makes the copy parallel)
    Edge { to: u32, params: Vec<u32> },
}

/// The input of the check.
pub struct SlotCheckInput<'a> {
    /// the events of each block, in execution order; block 0 is entered with every slot `Unknown`
    pub blocks: &'a [Vec<SEv>],
    /// slot index of each value (`None`: not in a slot, never checked) and its class
    pub slot: &'a [Option<u32>],
    pub class: &'a [u8],
    /// slots per class
    pub counts: [u32; super::slots::CLASSES],
}

/// A violation: the first read that does not find its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotError {
    pub rule: &'static str,
    pub block: usize,
    pub event: usize,
    pub value: u32,
    pub msg: String,
}

impl std::fmt::Display for SlotError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: block {} event {} value %{}: {}", self.rule, self.block, self.event, self.value, self.msg)
    }
}

const UNKNOWN: u32 = u32::MAX;
const CONFLICT: u32 = u32::MAX - 1;

/// Check the assignment; the first violation found is returned.
pub fn slotcheck(inp: &SlotCheckInput<'_>) -> Result<(), SlotError> {
    // S-1: every value that is written or read in a slot has one of its class
    let mut base = [0u32; super::slots::CLASSES];
    let mut total = 0u32;
    for c in 0..super::slots::CLASSES {
        base[c] = total;
        total += inp.counts[c];
    }
    let cell = |v: u32| -> Result<Option<usize>, String> {
        match inp.slot.get(v as usize).copied().flatten() {
            None => Ok(None),
            Some(s) => {
                let c = inp.class[v as usize] as usize;
                if s >= inp.counts[c] {
                    return Err(format!("slot {s} of class {c} is out of range ({} slots)", inp.counts[c]));
                }
                Ok(Some((base[c] + s) as usize))
            }
        }
    };
    let n = inp.blocks.len();
    let mut entry: Vec<Option<Vec<u32>>> = vec![None; n];
    if n == 0 {
        return Ok(());
    }
    entry[0] = Some(vec![UNKNOWN; total as usize]);
    let mut work: VecDeque<usize> = VecDeque::from([0]);
    let mut queued = vec![false; n];
    queued[0] = true;
    while let Some(b) = work.pop_front() {
        queued[b] = false;
        let mut st = entry[b].clone().expect("queued blocks have an entry state");
        let mut arms: Vec<Vec<u32>> = Vec::new();
        for (i, ev) in inp.blocks[b].iter().enumerate() {
            match ev {
                SEv::Def(v) => match cell(*v) {
                    Ok(Some(c)) => st[c] = *v,
                    Ok(None) => {}
                    Err(m) => return Err(SlotError { rule: "S-1", block: b, event: i, value: *v, msg: m }),
                },
                SEv::Use(v) => match cell(*v) {
                    Ok(Some(c)) => {
                        if st[c] != *v {
                            let held = match st[c] {
                                UNKNOWN => "nothing defined".to_string(),
                                CONFLICT => "a conflict of several values".to_string(),
                                w => format!("value %{w}"),
                            };
                            return Err(SlotError {
                                rule: "S-2",
                                block: b,
                                event: i,
                                value: *v,
                                msg: format!("its slot holds {held}"),
                            });
                        }
                    }
                    Ok(None) => {}
                    Err(m) => return Err(SlotError { rule: "S-1", block: b, event: i, value: *v, msg: m }),
                },
                SEv::ArmBegin => arms.push(st.clone()),
                SEv::ArmEnd => {
                    if let Some(saved) = arms.pop() {
                        st = saved;
                    }
                }
                SEv::Edge { to, params } => {
                    let mut out = st.clone();
                    for p in params {
                        match cell(*p) {
                            Ok(Some(c)) => out[c] = *p,
                            Ok(None) => {}
                            Err(m) => return Err(SlotError { rule: "S-3", block: b, event: i, value: *p, msg: m }),
                        }
                    }
                    let t = *to as usize;
                    let changed = match &mut entry[t] {
                        None => {
                            entry[t] = Some(out);
                            true
                        }
                        Some(old) => {
                            let mut ch = false;
                            for (o, n) in old.iter_mut().zip(&out) {
                                if *o != *n && *o != CONFLICT {
                                    *o = CONFLICT;
                                    ch = true;
                                }
                            }
                            ch
                        }
                    };
                    if changed && !queued[t] {
                        queued[t] = true;
                        work.push_back(t);
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(blocks: &[Vec<SEv>], slot: &[Option<u32>]) -> Result<(), SlotError> {
        let class = vec![0u8; slot.len()];
        let n = slot.iter().flatten().max().map_or(0, |m| m + 1);
        slotcheck(&SlotCheckInput { blocks, slot, class: &class, counts: [n, 0, 0, 0] })
    }

    #[test]
    fn a_read_after_the_slot_was_overwritten_is_rejected() {
        let b = vec![vec![SEv::Def(0), SEv::Def(1), SEv::Use(0)]];
        assert!(check(&b, &[Some(0), Some(1)]).is_ok());
        let e = check(&b, &[Some(0), Some(0)]).unwrap_err();
        assert_eq!((e.rule, e.value), ("S-2", 0));
    }

    #[test]
    fn a_value_defined_on_one_path_only_conflicts_at_the_join() {
        // 0 -> 1, 0 -> 2, both -> 3; v0 defined in 1 only, read in 3
        let b = vec![
            vec![SEv::Edge { to: 1, params: vec![] }, SEv::Edge { to: 2, params: vec![] }],
            vec![SEv::Def(0), SEv::Edge { to: 3, params: vec![] }],
            vec![SEv::Edge { to: 3, params: vec![] }],
            vec![SEv::Use(0)],
        ];
        assert!(check(&b, &[Some(0)]).is_err());
    }

    #[test]
    fn parameters_are_written_on_the_edge_as_a_parallel_move() {
        // v0 (slot 0) is read, then param v1 (slot 0) is written on the edge: fine, the read came first
        let b = vec![vec![SEv::Def(0), SEv::Use(0), SEv::Edge { to: 1, params: vec![1] }], vec![SEv::Use(1)]];
        assert!(check(&b, &[Some(0), Some(0)]).is_ok());
        // but a value that is live in the target must not share the slot of the parameter
        let b = vec![vec![SEv::Def(0), SEv::Edge { to: 1, params: vec![1] }], vec![SEv::Use(0), SEv::Use(1)]];
        assert!(check(&b, &[Some(0), Some(0)]).is_err());
    }

    #[test]
    fn an_arm_does_not_leak_its_writes_into_the_code_after_it() {
        let b = vec![
            vec![SEv::Def(0), SEv::ArmBegin, SEv::Def(1), SEv::Edge { to: 1, params: vec![] }, SEv::ArmEnd, SEv::Use(0)],
            vec![],
        ];
        assert!(check(&b, &[Some(0), Some(0)]).is_ok(), "the write of v1 happens on the arm path only");
    }

    #[test]
    fn loop_carried_values_are_checked_around_the_back_edge() {
        // 0: def v0, -> 1; 1 (header): use v0, def v1 (slot 0 = v0's slot: wrong, v0 is read again), edge back to 1
        let b = vec![
            vec![SEv::Def(0), SEv::Edge { to: 1, params: vec![] }],
            vec![SEv::Use(0), SEv::Def(1), SEv::Edge { to: 1, params: vec![] }],
        ];
        assert!(check(&b, &[Some(0), Some(0)]).is_err());
        assert!(check(&b, &[Some(0), Some(1)]).is_ok());
    }
}
