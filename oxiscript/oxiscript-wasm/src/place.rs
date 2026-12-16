//! `place_wasm`: the placement of every value of a function for the Wasm backend (stage 8.IR2 slices S2 and S3, spec
//! 4.3).
//!
//! What the code generator does with the local of a value is decided here, before any slot exists: a constant is
//! rematerialised at its reads (`Remat`, the old peephole's rule A), a single-definition copy of a value is an alias
//! of it (`Alias`, rule D), a definition read only by the very next operation stays on the operand stack (`Stack`,
//! rule B), one that is also read later is written by a `local.tee` (`Tee`, rule C), a definition nobody reads is
//! dropped (`Drop`). The same holds for the code generator's own temporaries, which are values of their own
//! (pseudo-values, spec 4.3): every one lives inside the one instruction that creates it.
//!
//! The model works on the **emission profile** of the function: the events (`local.get`, `local.set`, `local.tee`, a
//! constant, a `drop`, any other instruction as a barrier) in the order the code generator emits them, recorded by the
//! generator itself in its profile pass ([`crate::body::Mode::Profile`]) with the values as virtual locals. Whether
//! `set x; get x` are adjacent depends on how often an operation reads an operand, which raw locals `arith`, `divrem`
//! and `shift` take, the order of `moves`, the temporaries: the shape of the code of each operation, which is the code
//! generator's own and spread over a thousand lines. The profile *is* that description, taken from the generator
//! instead of written a second time, so the two cannot drift apart. The rules are the peephole's, run on the profile
//! instead of on bytes and **to their fixpoint** instead of for at most four rounds (the 4-round limit of the byte
//! peephole left `set t; get t` and `get x; drop` pairs undone in 5.7% of the functions, spec 8.IR2 S2 section 2.3).
//!
//! The decisions are per local, so a rule that decided only some writes of a local cannot be carried out by the
//! emission, which acts per local; such a local is left alone (frozen) and the model runs again.

use crate::body::{Act, E};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum K {
    Get(u32),
    Set(u32),
    Tee(u32),
    Const,
    Drop,
    /// any other instruction: nothing moves across it
    Other,
    /// no instruction: ignored when looking for neighbours
    Mark,
}

#[derive(Clone, Copy, Debug)]
struct It {
    k: K,
    e: E,
    /// a `drop` that replaced the `local.set` of a local nobody reads
    dead_drop: Option<u32>,
    /// a `tee` that rule C made of a `set; get` pair (the emitter's own `tee` is `false`)
    from_pair: bool,
    /// the ordinal of this write among all writes of its local in the profile (`u32::MAX`: not a write)
    ord: u32,
}

/// What a rule decided about one local.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dec {
    Remat,
    Alias(u32),
    Stack,
    Tee,
    Drop,
}

/// The result of the model.
pub(crate) struct Plan {
    /// the action of every virtual local (index = virtual local)
    pub acts: Vec<Act>,
    /// the events of the code that follows the plan (what an emission from `acts` produces)
    pub stream: Vec<E>,
    /// rounds of the rules until nothing changed (summed over the runs)
    pub rounds: u32,
    /// locals no decision could cover (left as plain slots)
    pub frozen: u32,
    /// the write sites that are a `tee` (for the locals with act `Tee`; their other writes are plain)
    pub tee_sites: HashSet<(u32, u32)>,
}

fn classify(e: E, frozen: &[bool]) -> K {
    let f = |x: u32| frozen.get(x as usize).copied().unwrap_or(false);
    match e {
        E::Get(x) if !f(x) => K::Get(x),
        E::Set(x, _) if !f(x) => K::Set(x),
        E::Tee(x, _) if !f(x) => K::Tee(x),
        E::Const => K::Const,
        E::Drop => K::Drop,
        E::Get(_) | E::Set(..) | E::Tee(..) | E::Other => K::Other,
        E::BlockBegin(_) | E::BlockEnd | E::ArmBegin | E::ArmEnd | E::Edge(_) => K::Mark,
    }
}

struct Rec {
    dec: HashMap<u32, Dec>,
    hits: HashMap<u32, u32>,
    conflict: HashSet<u32>,
    /// the write sites (local, ordinal) rule C made a `tee` of: a local written at several places (a block parameter
    /// of a merge) can have one of its writes followed directly by a read and the others not
    tee_sites: HashSet<(u32, u32)>,
}

impl Rec {
    fn hit(&mut self, x: u32, d: Dec) {
        if self.dec.insert(x, d).is_some_and(|old| old != d) {
            self.conflict.insert(x);
        }
        *self.hits.entry(x).or_insert(0) += 1;
    }
}

/// The index of the next item after `i` that is an instruction.
fn next(items: &[It], i: usize) -> Option<usize> {
    (i + 1..items.len()).find(|&j| items[j].k != K::Mark)
}

/// Decide the placement of the locals of one function. `is_param`: virtual locals that are function parameters (fixed
/// storage, never written); `n`: number of virtual locals.
pub(crate) fn plan(events: &[E], is_param: &[bool], n: usize) -> Plan {
    let mut frozen = vec![false; n];
    let mut rounds = 0;
    let mut writes: HashMap<u32, u32> = HashMap::new();
    for e in events {
        if let E::Set(x, _) | E::Tee(x, _) = e {
            *writes.entry(*x).or_insert(0) += 1;
        }
    }
    // the decisions that cover all writes of a local are used; the others freeze their local and the model runs
    // again (a local is frozen at most once, so at most `n + 1` runs; in practice none or one)
    for _ in 0..16 {
        let mut ord: HashMap<u32, u32> = HashMap::new();
        let mut items: Vec<It> = events
            .iter()
            .map(|&e| {
                let o = match e {
                    E::Set(x, _) | E::Tee(x, _) => {
                        let c = ord.entry(x).or_insert(0);
                        *c += 1;
                        *c - 1
                    }
                    _ => u32::MAX,
                };
                It { k: classify(e, &frozen), e, dead_drop: None, from_pair: false, ord: o }
            })
            .collect();
        let mut rec = Rec { dec: HashMap::new(), hits: HashMap::new(), conflict: HashSet::new(), tee_sites: HashSet::new() };
        let mut done = false;
        for _ in 0..256 {
            rounds += 1;
            let before = items.len();
            let changed = round(&mut items, is_param, &mut rec);
            if !changed && items.len() == before {
                done = true;
                break;
            }
        }
        let mut bad: Vec<u32> = rec.conflict.iter().copied().collect();
        for (x, d) in &rec.dec {
            // a `tee` is decided per write site; every other decision covers all writes of the local
            if *d != Dec::Tee && rec.hits.get(x) != writes.get(x) {
                bad.push(*x);
            }
        }
        // a `drop` left behind a push, for a local whose dead writes were not all taken: not carried out
        for w in items.windows(2) {
            if let (K::Get(_) | K::Const, Some(x)) = (w[0].k, w[1].dead_drop) {
                bad.push(x);
            }
        }
        bad.sort_unstable();
        bad.dedup();
        if bad.is_empty() && done {
            let mut acts = vec![Act::Slot; n];
            for (x, d) in &rec.dec {
                acts[*x as usize] = match *d {
                    Dec::Remat => Act::Remat,
                    Dec::Alias(a) => Act::Alias(a),
                    Dec::Stack => Act::Stack,
                    Dec::Tee => Act::Tee,
                    Dec::Drop => Act::Drop,
                };
            }
            let stream = items.iter().map(|i| i.e).collect();
            return Plan { acts, stream, rounds, frozen: frozen.iter().filter(|f| **f).count() as u32, tee_sites: rec.tee_sites };
        }
        if bad.is_empty() {
            // the rounds did not converge: place nothing
            frozen.iter_mut().for_each(|f| *f = true);
        } else {
            for x in bad {
                frozen[x as usize] = true;
            }
        }
    }
    Plan { acts: vec![Act::Slot; n], stream: events.to_vec(), rounds, frozen: n as u32, tee_sites: HashSet::new() }
}

fn counts(items: &[It]) -> (HashMap<u32, u32>, HashMap<u32, u32>) {
    let mut reads = HashMap::new();
    let mut writes = HashMap::new();
    for it in items {
        match it.k {
            K::Get(x) => *reads.entry(x).or_insert(0) += 1,
            K::Set(x) | K::Tee(x) => *writes.entry(x).or_insert(0) += 1,
            _ => {}
        }
    }
    (reads, writes)
}

/// One round of the rules: A (constants) and D (copies) first; when neither applies B and C (`set x; get x`) and the
/// dead writes. Returns whether anything changed.
fn round(items: &mut Vec<It>, is_param: &[bool], rec: &mut Rec) -> bool {
    let param = |x: u32| is_param.get(x as usize).copied().unwrap_or(false);
    let (_, writes) = counts(items);
    let w = |x: u32| writes.get(&x).copied().unwrap_or(0);

    // A: constants; D: copies
    let mut const_of: HashSet<u32> = HashSet::new();
    let mut alias_of: HashMap<u32, u32> = HashMap::new();
    let mut dead = vec![false; items.len()];
    let idx: Vec<usize> = (0..items.len()).filter(|&i| items[i].k != K::Mark).collect();
    for p in 0..idx.len().saturating_sub(1) {
        let (i, j) = (idx[p], idx[p + 1]);
        if dead[i] || dead[j] {
            continue;
        }
        match (items[i].k, items[j].k) {
            (K::Const, K::Set(x)) if !param(x) && w(x) == 1 => {
                const_of.insert(x);
                rec.hit(x, Dec::Remat);
                dead[i] = true;
                dead[j] = true;
            }
            (K::Get(a), K::Set(b)) if !param(b) && b != a && w(b) == 1 && ((param(a) && w(a) == 0) || (!param(a) && w(a) == 1)) => {
                alias_of.insert(b, a);
                rec.hit(b, Dec::Alias(a));
                dead[i] = true;
                dead[j] = true;
            }
            _ => {}
        }
    }
    // a copy of a copy: resolve chains, and a copy of a constant becomes that constant
    let resolve = |mut x: u32| {
        let mut n = 0;
        while let Some(a) = alias_of.get(&x) {
            x = *a;
            n += 1;
            if n > 64 {
                break;
            }
        }
        x
    };
    if !const_of.is_empty() || !alias_of.is_empty() {
        let mut out = Vec::with_capacity(items.len());
        for (i, it) in items.iter().enumerate() {
            if dead[i] {
                continue;
            }
            let mut it = *it;
            if let K::Get(x) = it.k {
                let t = resolve(x);
                if const_of.contains(&t) {
                    it = It { k: K::Const, e: E::Const, dead_drop: None, from_pair: false, ord: u32::MAX };
                } else if t != x {
                    it = It { k: K::Get(t), e: E::Get(t), dead_drop: None, from_pair: false, ord: u32::MAX };
                }
            }
            out.push(it);
        }
        *items = out;
        return true;
    }

    // B / C: set x; get x
    let (reads, writes) = counts(items);
    let w2 = |x: u32| writes.get(&x).copied().unwrap_or(0);
    let r2 = |x: u32| reads.get(&x).copied().unwrap_or(0);
    let _ = w2;
    let mut out: Vec<It> = Vec::with_capacity(items.len());
    let mut changed = false;
    let mut i = 0;
    while i < items.len() {
        let it = items[i];
        let nx = next(items, i);
        // a value that is pushed only to be dropped
        if matches!(it.k, K::Get(_) | K::Const) && nx.is_some_and(|j| items[j].k == K::Drop) {
            let j = nx.expect("checked");
            // the markers between the two stay
            out.extend(items[i + 1..j].iter().copied());
            i = j + 1;
            changed = true;
            continue;
        }
        if let K::Set(x) = it.k {
            if let Some(j) = nx {
                if let K::Get(y) = items[j].k {
                    if x == y {
                        if r2(x) == 1 {
                            rec.hit(x, Dec::Stack);
                        } else {
                            rec.hit(x, Dec::Tee);
                            rec.tee_sites.insert((x, it.ord));
                            let e = match it.e {
                                E::Set(_, edge) => E::Tee(x, edge),
                                other => other,
                            };
                            // the `tee` is where the `set` was; the markers between the two stay behind it
                            out.push(It { k: K::Tee(x), e, dead_drop: None, from_pair: true, ord: it.ord });
                        }
                        out.extend(items[i + 1..j].iter().copied());
                        i = j + 1;
                        changed = true;
                        continue;
                    }
                }
            }
            if r2(x) == 0 && !param(x) {
                rec.hit(x, Dec::Drop);
                out.push(It { k: K::Drop, e: E::Drop, dead_drop: Some(x), from_pair: false, ord: u32::MAX });
                i += 1;
                changed = true;
                continue;
            }
        }
        if let K::Tee(x) = it.k {
            if r2(x) == 0 && !param(x) {
                // nobody reads it: the value just stays on the stack; for a `tee` that rule C made of a pair this is
                // the same as rule B (the pair was already counted), for the generator's own `tee` it is a decision
                if !it.from_pair {
                    rec.hit(x, Dec::Stack);
                } else {
                    rec.dec.insert(x, Dec::Stack);
                    rec.tee_sites.remove(&(x, it.ord));
                }
                i += 1;
                changed = true;
                continue;
            }
        }
        out.push(it);
        i += 1;
    }
    *items = out;
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(x: u32) -> E {
        E::Set(x, false)
    }

    #[test]
    fn a_constant_is_rematerialised_and_a_copy_is_an_alias() {
        // 0 is a parameter; x1 = const; x2 = x0; read both
        let ev = [E::Const, set(1), E::Get(0), set(2), E::Get(1), E::Other, E::Get(2), E::Other];
        let p = plan(&ev, &[true, false, false], 3);
        assert_eq!(p.acts[1], Act::Remat);
        assert_eq!(p.acts[2], Act::Alias(0));
        assert_eq!(p.stream, vec![E::Const, E::Other, E::Get(0), E::Other]);
    }

    #[test]
    fn set_get_is_the_stack_with_one_reader_and_a_tee_with_more() {
        let ev = [E::Other, set(1), E::Get(1), E::Other, E::Other, set(2), E::Get(2), E::Other, E::Get(2), E::Other];
        let p = plan(&ev, &[false; 3], 3);
        assert_eq!(p.acts[1], Act::Stack);
        assert_eq!(p.acts[2], Act::Tee);
        assert_eq!(p.stream, vec![E::Other, E::Other, E::Other, E::Tee(2, false), E::Other, E::Get(2), E::Other]);
    }

    #[test]
    fn a_dead_write_drops_and_the_push_it_took_goes_with_it() {
        let ev = [E::Get(0), set(1), E::Other, E::Other, set(2)];
        let p = plan(&ev, &[true, false, false], 3);
        // x1 is a copy of the parameter nobody reads: an alias whose push goes with it; x2 is a dead write
        assert_eq!(p.acts[1], Act::Alias(0));
        assert_eq!(p.acts[2], Act::Drop);
        assert_eq!(p.stream, vec![E::Other, E::Other, E::Drop]);
    }

    #[test]
    fn the_rules_run_to_their_fixpoint_not_for_four_rounds() {
        // a chain: x1 = param; x2 = x1 ... each copy is an alias of the one before; resolved in one round, then the
        // stack pairs the chain exposes
        let mut ev = vec![E::Other, set(1)];
        for i in 1..40u32 {
            ev.push(E::Get(i));
            ev.push(set(i + 1));
        }
        ev.push(E::Get(40));
        ev.push(E::Other);
        let p = plan(&ev, &vec![false; 41], 41);
        assert_eq!(p.stream, vec![E::Other, E::Other], "everything left is the instruction that made x1 and the one that reads it");
        assert_eq!(p.frozen, 0);
    }

    #[test]
    fn a_tee_nobody_reads_disappears() {
        let ev = [E::Other, E::Tee(1, false), E::Drop];
        let p = plan(&ev, &[false; 2], 2);
        assert_eq!(p.acts[1], Act::Stack);
        assert_eq!(p.stream, vec![E::Other, E::Drop]);
    }

    #[test]
    fn a_tee_is_decided_per_write_site() {
        // x1 is written twice (a block parameter of a merge); only the first write is followed by a read
        let ev = [E::Other, set(1), E::Get(1), E::Other, E::Other, set(1), E::Other, E::Other, E::Get(1), E::Other];
        let p = plan(&ev, &[false; 2], 2);
        assert_eq!(p.acts[1], Act::Tee);
        assert!(p.tee_sites.contains(&(1, 0)) && !p.tee_sites.contains(&(1, 1)));
        assert_eq!(p.frozen, 0);
        assert_eq!(p.stream[1], E::Tee(1, false));
        assert_eq!(p.stream[4], E::Set(1, false));
    }

    #[test]
    fn a_stack_decision_that_covers_only_some_writes_freezes_the_local() {
        // x1 is written twice and read once, the read follows the first write: it cannot stay on the stack
        let ev = [E::Other, set(1), E::Get(1), E::Other, E::Other, set(1), E::Other];
        let p = plan(&ev, &[false; 2], 2);
        assert_eq!(p.acts[1], Act::Slot);
        assert_eq!(p.frozen, 1);
        assert_eq!(p.stream.len(), ev.len());
    }
}
