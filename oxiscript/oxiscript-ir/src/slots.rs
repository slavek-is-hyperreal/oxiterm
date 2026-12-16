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
/// a fixed parameter); `class[v]`: its slot class. The values below `own_below` are the values of the program; the ones
/// above are the backend's temporaries (the Wasm code generator's scratch locals). With `share == false` the program's
/// values get one slot of their own each (the temporaries are still coloured among themselves).
pub fn assign_slots(lr: &LiveRanges, need: &[bool], class: &[SlotClass], share: bool, own_below: usize, hints: &[Vec<u32>]) -> SlotMap {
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
    // Candidates, best first: with the copy hints and with slots kept for waiting copy partners, with the hints only, and
    // without either (the plain colouring). Per class the first candidate that needs no more slots than the best does.
    let bound = max_live(lr, need, class);
    let mut cands: Vec<SlotMap> = Vec::new();
    for (use_hints, keep) in [(true, true), (true, false), (false, false)] {
        let h: &[Vec<u32>] = if use_hints { hints } else { &[] };
        let hulls = colour_hulls(lr, need, class, h, keep);
        let reaches = (0..CLASSES).all(|c| hulls.counts[c] <= bound[c]);
        cands.push(hulls);
        if !reaches {
            // the hole-aware colouring is only needed where the hulls are looser than the exact ranges
            cands.push(colour_with_holes(lr, need, class, h, keep));
        }
        // a candidate that needs only as many slots as values are ever live together is optimal: stop
        if cands.iter().any(|m| (0..CLASSES).all(|c| m.counts[c] <= bound[c])) {
            break;
        }
    }
    for c in 0..CLASSES {
        let best = cands.iter().map(|m| m.counts[c]).min().unwrap_or(0);
        let from = cands.iter().find(|m| m.counts[c] == best).expect("a candidate");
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

/// Is a value that is still to be coloured waiting for this slot, because it is a copy partner of one that sits there,
/// and does `v` overlap that partner (so taking the slot would force the partner elsewhere)? `waiting[slot]` lists the
/// partners recorded when values were placed in the slot; the ones coloured since are dropped here.
fn wanted(lr: &LiveRanges, v: u32, waiting: &mut [Vec<u32>], slot: u32, assigned: &[Option<u32>]) -> bool {
    let overlap = |a: &[(u32, u32)], b: &[(u32, u32)]| a.iter().any(|&(x, y)| b.iter().any(|&(u, w)| x < w && u < y));
    let Some(ws) = waiting.get_mut(slot as usize) else { return false };
    ws.retain(|h| assigned[*h as usize].is_none());
    ws.iter().any(|h| *h != v && overlap(&lr.ranges[v as usize], &lr.ranges[*h as usize]))
}

/// Record that `v` now sits in `slot`: its uncoloured copy partners wait for it.
fn place_waiting(waiting: &mut Vec<Vec<u32>>, slot: usize, v: u32, hints: &[Vec<u32>], assigned: &[Option<u32>]) {
    if waiting.len() <= slot {
        waiting.resize(slot + 1, Vec::new());
    }
    if let Some(hs) = hints.get(v as usize) {
        waiting[slot].extend(hs.iter().copied().filter(|h| assigned[*h as usize].is_none()));
    }
}

/// Greedy colouring in the order of the first position of each value; a value takes the lowest slot in which none of
/// the values already placed has an overlapping interval.
fn colour_with_holes(lr: &LiveRanges, need: &[bool], class: &[SlotClass], hints: &[Vec<u32>], keep: bool) -> SlotMap {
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
    let mut waiting: Vec<Vec<Vec<u32>>> = vec![Vec::new(); CLASSES];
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
        // a value that is copied to or from another (a block parameter and its arguments) prefers that one's slot: the copy
        // of an edge then reads and writes the same slot
        let hinted = hints
            .get(v)
            .into_iter()
            .flatten()
            .filter(|h| class[**h as usize] as usize == c)
            .filter_map(|h| map.slot[*h as usize])
            .find(|s| (*s as usize) < taken[c].len() && free(&taken[c][*s as usize]));
        let unwanted = || (0..taken[c].len()).find(|&k| free(&taken[c][k]) && !(keep && wanted(lr, v as u32, &mut waiting[c], k as u32, &map.slot)));
        let k = match hinted.map(|s| s as usize).or_else(unwanted) {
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
        place_waiting(&mut waiting[c], k, v as u32, hints, &map.slot);
    }
    for c in 0..CLASSES {
        map.counts[c] = taken[c].len() as u32;
    }
    map
}

/// Linear scan over the hulls `[first, last)` of the ranges: optimal for an interval graph.
fn colour_hulls(lr: &LiveRanges, need: &[bool], class: &[SlotClass], hints: &[Vec<u32>], keep: bool) -> SlotMap {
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
    let mut waiting: Vec<Vec<Vec<u32>>> = vec![Vec::new(); CLASSES];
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
        let preferred = hints.get(v as usize).into_iter().flatten().filter(|h| class[**h as usize] as usize == c).filter_map(|h| map.slot[*h as usize]).find(|s| free[c].contains(s));
        // without a hint: the lowest free slot that no overlapping later value is waiting for (a block parameter whose
        // argument sits there); if there is none, a new slot (the waiting value takes the old one, so the count is the same)
        let unwanted = || free[c].iter().copied().find(|s| !(keep && wanted(lr, v, &mut waiting[c], *s, &map.slot)));
        let sl = match preferred.or_else(unwanted) {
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
        place_waiting(&mut waiting[c], sl as usize, v, hints, &map.slot);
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
        let m = assign_slots(&l, &[true; 3], &[0; 3], true, 3, &[]);
        assert_eq!(m.slot, vec![Some(0), Some(0), Some(1)]);
        assert_eq!(m.counts[0], 2);
    }

    #[test]
    fn a_hole_is_reused_but_only_where_the_other_range_has_none() {
        // v0 live in [1,3) and [8,10); v1 live in [4,7); v2 in [2,9) overlaps both pieces of v0
        let l = lr(&[&[(1, 3), (8, 10)], &[(4, 7)], &[(2, 9)]]);
        let m = assign_slots(&l, &[true; 3], &[0; 3], true, 3, &[]);
        assert_eq!(m.slot[0], Some(0));
        assert_eq!(m.slot[1], Some(0), "v1 fits in the hole of v0");
        assert_ne!(m.slot[2], m.slot[0]);
        assert_ne!(m.slot[2], m.slot[1]);
    }

    #[test]
    fn classes_are_separate_and_no_share_gives_every_value_its_own_slot() {
        let l = lr(&[&[(1, 2)], &[(5, 6)], &[(1, 2)]]);
        let shared = assign_slots(&l, &[true; 3], &[0, 0, 1], true, 3, &[]);
        assert_eq!(shared.counts, [1, 1, 0, 0]);
        let own = assign_slots(&l, &[true, false, true], &[0, 0, 1], false, 3, &[]);
        assert_eq!(own.slot, vec![Some(0), None, Some(0)]);
        assert_eq!(own.counts, [1, 1, 0, 0]);
    }
}
