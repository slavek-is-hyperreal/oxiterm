//! Slot assignment (stage 8.IR2 slice S3, spec 4.4): which storage slot each value that needs one gets, per slot class.
//!
//! The allocator never spills: a Wasm function declares as many locals as it needs and a frame has as many fields as
//! it needs, so colouring alone is the allocator and the number of slots of a class is the number of values of that
//! class that are ever live together (at the granularity of the positions of [`crate::liveness::LiveRanges`]).
//!
//! Values are coloured in the order of their first position (their definition; the layout order puts a definition
//! before every block it dominates, so a value is coloured after every value that is live at its definition) and
//! each takes the lowest slot of its class in which none of the values already there has an overlapping range.
//! Two values interfere exactly when their ranges (the union of the stretches in which each is live) overlap, so the
//! colouring is valid for any ranges, also the wider-than-exact ones a backend may hand in; for the exact ranges of
//! strict SSA it uses as many slots as the maximum number of simultaneously live values (Hack, Grund, Goos).

use crate::liveness::LiveRanges;
use std::collections::BTreeMap;

/// The slot class of a value: for the Wasm backend 0 `i32`, 1 `i64`, 2 `f32`, 3 `f64` (the order the locals are
/// declared in).
pub type SlotClass = u8;

/// Number of slot classes the allocator knows.
pub const CLASSES: usize = 4;

/// The result of [`assign_slots`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SlotMap {
    /// slot index (within its class) per value; `None` for a value that has no slot
    pub slot: Vec<Option<u32>>,
    /// how many slots each class needs
    pub counts: [u32; CLASSES],
}

/// Assign slots. `need[v]`: the value lives in a slot (not rematerialised, not on the operand stack, not an alias, not
/// a fixed parameter); `class[v]`: its slot class. With `share == false` the values below `own_below` (the values of the
/// program; the ones above are the backend's temporaries) get one slot of their own each, in value order, the shape of
/// the code before slots were shared; the temporaries are coloured among themselves in slots after those.
pub fn assign_slots(lr: &LiveRanges, need: &[bool], class: &[SlotClass], share: bool, own_below: usize) -> SlotMap {
    let n = need.len();
    let mut map = SlotMap { slot: vec![None; n], counts: [0; CLASSES] };
    let mut need_shared: Vec<bool> = need.to_vec();
    if !share {
        for v in 0..n.min(own_below) {
            if need[v] {
                let c = class[v] as usize;
                map.slot[v] = Some(map.counts[c]);
                map.counts[c] += 1;
                need_shared[v] = false;
            }
        }
    }
    let need = &need_shared[..];
    let first = map.counts;
    let hulls = colour_hulls(lr, need, class);
    // the number of values of a class that are ever live together is a lower bound for every colouring; when the plain
    // interval colouring of the hulls reaches it, it is optimal and the hole-aware colouring (quadratic in the number of
    // values times slots) is not needed
    let bound = max_live(lr, need, class);
    let holes = if (0..CLASSES).all(|c| hulls.counts[c] <= bound[c]) { None } else { Some(colour_with_holes(lr, need, class)) };
    // per class, the colouring that needs fewer slots (the hole-aware greedy is optimal for the exact ranges of strict
    // SSA, but a backend may hand in wider or non-SSA ranges, for which the plain interval colouring of the hulls is the
    // safety net: its slot count is the maximum number of overlapping hulls)
    for c in 0..CLASSES {
        let from = match &holes {
            Some(h) if h.counts[c] < hulls.counts[c] => h,
            _ => &hulls,
        };
        map.counts[c] = first[c] + from.counts[c];
        for v in 0..n {
            if need[v] && class[v] as usize == c {
                map.slot[v] = from.slot[v].map(|s| s + first[c]);
            }
        }
    }
    map
}

/// Per class, the largest number of values live at one position (the ranges as given, holes included).
fn max_live(lr: &LiveRanges, need: &[bool], class: &[SlotClass]) -> [u32; CLASSES] {
    let mut ev: Vec<Vec<(u32, i32)>> = vec![Vec::new(); CLASSES];
    for v in 0..need.len() {
        if need[v] {
            for &(a, b) in &lr.ranges[v] {
                ev[class[v] as usize].push((a, 1));
                ev[class[v] as usize].push((b, -1));
            }
        }
    }
    let mut out = [0u32; CLASSES];
    for c in 0..CLASSES {
        ev[c].sort_unstable_by_key(|&(p, d)| (p, d));
        let (mut cur, mut max) = (0i32, 0i32);
        for &(_, d) in &ev[c] {
            cur += d;
            max = max.max(cur);
        }
        out[c] = max as u32;
    }
    out
}

/// Greedy colouring in the order of the first position of each value; a value takes the lowest slot in which none of
/// the values already placed has an overlapping interval.
fn colour_with_holes(lr: &LiveRanges, need: &[bool], class: &[SlotClass]) -> SlotMap {
    let n = need.len();
    let mut map = SlotMap { slot: vec![None; n], counts: [0; CLASSES] };
    let mut order: Vec<(u32, u32)> = Vec::new();
    for v in 0..n {
        if need[v] {
            // a needed value that is never defined or used has no range: it owns no storage
            if let Some(first) = lr.ranges[v].first() {
                order.push((first.0, v as u32));
            }
        }
    }
    order.sort_unstable();
    // per class, per slot: the intervals already placed there, by start
    let mut taken: Vec<Vec<BTreeMap<u32, u32>>> = vec![Vec::new(); CLASSES];
    for &(_, v) in &order {
        let v = v as usize;
        let c = class[v] as usize;
        let rs = &lr.ranges[v];
        let free = |slot: &BTreeMap<u32, u32>| {
            rs.iter().all(|&(a, b)| match slot.range(..b).next_back() {
                Some((_, &end)) => end <= a,
                None => true,
            })
        };
        let k = match taken[c].iter().position(free) {
            Some(k) => k,
            None => {
                taken[c].push(BTreeMap::new());
                taken[c].len() - 1
            }
        };
        for &(a, b) in rs {
            taken[c][k].insert(a, b);
        }
        map.slot[v] = Some(k as u32);
    }
    for c in 0..CLASSES {
        map.counts[c] = taken[c].len() as u32;
    }
    map
}

/// Linear scan over the hulls `[first, last)` of the ranges: optimal for an interval graph.
fn colour_hulls(lr: &LiveRanges, need: &[bool], class: &[SlotClass]) -> SlotMap {
    use std::cmp::Reverse;
    use std::collections::{BTreeSet, BinaryHeap};
    let n = need.len();
    let mut map = SlotMap { slot: vec![None; n], counts: [0; CLASSES] };
    let mut order: Vec<(u32, u32, u32)> = Vec::new();
    for v in 0..n {
        if need[v] {
            if let (Some(first), Some(last)) = (lr.ranges[v].first(), lr.ranges[v].last()) {
                order.push((first.0, last.1, v as u32));
            }
        }
    }
    order.sort_unstable();
    let mut free: Vec<BTreeSet<u32>> = vec![BTreeSet::new(); CLASSES];
    let mut active: Vec<BinaryHeap<Reverse<(u32, u32)>>> = vec![BinaryHeap::new(); CLASSES];
    for &(a, b, v) in &order {
        let c = class[v as usize] as usize;
        while let Some(&Reverse((end, sl))) = active[c].peek() {
            if end <= a {
                active[c].pop();
                free[c].insert(sl);
            } else {
                break;
            }
        }
        let sl = match free[c].iter().next().copied() {
            Some(s) => {
                free[c].remove(&s);
                s
            }
            None => {
                map.counts[c] += 1;
                map.counts[c] - 1
            }
        };
        active[c].push(Reverse((b, sl)));
        map.slot[v as usize] = Some(sl);
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lr(r: &[&[(u32, u32)]]) -> LiveRanges {
        LiveRanges { ranges: r.iter().map(|x| x.to_vec()).collect() }
    }

    #[test]
    fn disjoint_values_share_and_overlapping_ones_do_not() {
        let l = lr(&[&[(1, 4)], &[(4, 6)], &[(2, 5)]]);
        let m = assign_slots(&l, &[true; 3], &[0; 3], true, 3);
        assert_eq!(m.slot, vec![Some(0), Some(0), Some(1)]);
        assert_eq!(m.counts[0], 2);
    }

    #[test]
    fn a_hole_is_reused_but_only_where_the_other_range_has_none() {
        // v0 live in [1,3) and [8,10); v1 live in [4,7); v2 in [2,9) overlaps both pieces of v0
        let l = lr(&[&[(1, 3), (8, 10)], &[(4, 7)], &[(2, 9)]]);
        let m = assign_slots(&l, &[true; 3], &[0; 3], true, 3);
        assert_eq!(m.slot[0], Some(0));
        assert_eq!(m.slot[1], Some(0), "v1 fits in the hole of v0");
        assert_ne!(m.slot[2], m.slot[0]);
        assert_ne!(m.slot[2], m.slot[1]);
    }

    #[test]
    fn classes_are_separate_and_no_share_gives_every_value_its_own_slot() {
        let l = lr(&[&[(1, 2)], &[(5, 6)], &[(1, 2)]]);
        let shared = assign_slots(&l, &[true; 3], &[0, 0, 1], true, 3);
        assert_eq!(shared.counts, [1, 1, 0, 0]);
        let own = assign_slots(&l, &[true, false, true], &[0, 0, 1], false, 3);
        assert_eq!(own.slot, vec![Some(0), None, Some(0)]);
        assert_eq!(own.counts, [1, 1, 0, 0]);
    }
}
