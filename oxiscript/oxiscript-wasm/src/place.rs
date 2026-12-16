//! `place_wasm`: the placement of every value of a function for the Wasm backend (stage 8.IR2 slice S2, spec 4.3).
//!
//! The decisions are the ones `peephole.rs` takes on bytes (rules A to D and "a write nobody reads is dropped"),
//! stated per IR value: constants are rematerialised ([`Place::Remat`]), single-definition copies are aliases of
//! their source, a definition read only by the next emitted operation stays on the operand stack, a definition
//! also read later is a `tee`, a value nobody reads is dropped. The code generator then emits from the placement
//! ([`crate::body::Body`] carries it out), so the byte peephole finds nothing left to do on the locals of IR
//! values and keeps only the code generator's own temporaries.
//!
//! How the decisions are derived. The shape of the code an operation emits (how often it reads an operand, which
//! instruction follows its definition, the raw locals `arith`, `divrem` and `shift` take) is the code generator's
//! own, spread over a thousand lines; a second description of it would have to be kept in step by hand. The first
//! emission of a body (every value in its own slot, the shape v1 emitted) is therefore the description: the
//! decisions are read off that stream by the peephole's own round machine, keyed by IR value, and the second
//! emission applies them. The result is byte-identical to v1 by construction wherever the decisions describe the
//! whole rewrite (they do, or [`place_wasm`] declines and the first emission is kept). Slice S3 replaces this
//! derivation by liveness on the IR and removes the byte peephole.

use oxiscript_ir::place::Place;
use oxiscript_ir::{Func, ValueId};

use crate::body::Act;
use crate::peephole::{Dec, Decisions};

/// The placement of the locals of one function: a [`Place`] for every IR value, and the decisions about locals that
/// no [`Place`] can name: a code-generator temporary that is a copy or a constant (the byte peephole's rules A and D
/// hold for those as for any local written once), and an IR value that is a copy of such a temporary.
pub(crate) struct Placement {
    pub place: Vec<Place>,
    pub extra: Vec<(u32, Act)>,
}

/// The placement of every value of `f` from the decisions the peephole took on the first emission of its body
/// (`loc`: the Wasm local of every value; locals `< ir_end` belong to IR values).
pub(crate) fn place_wasm(f: &Func, loc: &[u32], dec: &Decisions, ir_end: u32) -> Option<Placement> {
    let mut value_of = vec![u32::MAX; ir_end as usize];
    for (v, l) in loc.iter().enumerate() {
        if *l < ir_end {
            value_of[*l as usize] = v as u32;
        }
    }
    let ir = |x: u32| -> Option<u32> { value_of.get(x as usize).copied().filter(|v| *v != u32::MAX) };
    let mut place = vec![Place::Slot; f.values.len()];
    let mut extra = Vec::new();
    let mut keys: Vec<_> = dec.dec.iter().collect();
    keys.sort_by_key(|(k, _)| **k);
    for (&x, &d) in keys {
        let target = match d {
            Dec::Alias(a) => Some(a),
            _ => None,
        };
        match (ir(x), target.map(ir)) {
            // an IR value: a Place, unless it aliases a temporary
            (Some(v), None | Some(Some(_))) => {
                place[v as usize] = match d {
                    Dec::Remat => Place::Remat,
                    Dec::Alias(_) => Place::Alias(ValueId(target.and_then(ir)?)),
                    Dec::Stack => Place::Stack,
                    Dec::Tee => Place::Tee,
                    Dec::Drop | Dec::DropKeep => Place::Drop,
                };
                if d == Dec::DropKeep {
                    extra.push((x, Act::DropKeep));
                }
            }
            // anything else is a copy or a constant (only those are recorded for temporaries)
            _ => extra.push((
                x,
                match d {
                    Dec::Remat => Act::Remat,
                    Dec::Alias(a) => Act::Alias(a),
                    _ => return None,
                },
            )),
        }
    }
    Some(Placement { place, extra })
}

/// The placements as the code generator's per-local actions.
pub(crate) fn acts(p: &Placement, loc: &[u32]) -> Vec<Act> {
    let mut all: Vec<(u32, Act)> = Vec::new();
    for (v, pl) in p.place.iter().enumerate() {
        let a = match pl {
            Place::Remat => Act::Remat,
            Place::Alias(t) => Act::Alias(loc[t.0 as usize]),
            Place::Stack => Act::Stack,
            Place::Tee => Act::Tee,
            Place::Drop => Act::Drop,
            _ => continue,
        };
        all.push((loc[v], a));
    }
    // decisions no Place names, and the refinements of a Place (the `drop` of a write that stays), come last
    all.extend(p.extra.iter().copied());
    let n = all.iter().map(|(l, _)| *l as usize + 1).max().unwrap_or(0);
    let mut acts = vec![Act::Slot; n];
    for (l, a) in all {
        acts[l as usize] = a;
    }
    acts
}
