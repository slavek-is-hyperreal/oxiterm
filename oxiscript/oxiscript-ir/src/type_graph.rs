//! Type-graph reachability analysis over OxiIR modules (stage 8.Perf.2c).
//!
//! Builds a directed graph over the managed types of a [`Module`] (declared
//! structs/classes, union variants, closure environments, strings, and array
//! types). Edges represent "releasing an object of type A may transitively
//! release an object of type B" (through fields, union variants, closure
//! captures, or array elements).
//!
//! Unknown `ref` types and closure values (`fn(...) -> ...`) are treated
//! conservatively as `TOP` (reaching every managed type), because a closure
//! value may capture arbitrary types not visible in its signature.

use crate::print::ty_text;
use crate::types::{Field, Module, Ty, TypeKind, MAX_TYPE_DEPTH};
use std::collections::BTreeMap;

/// Node identifier in [`TypeGraph`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub usize);

impl NodeId {
    /// Conservative top node: unknown types and closure values (`Ty::Fn`), which
    /// may capture or reach any managed type in the module.
    pub const TOP: NodeId = NodeId(0);
    /// Leaf string type (`Ty::Str`).
    pub const STR: NodeId = NodeId(1);
}

const MAX_VISIT_STEPS: usize = 200_000;

/// Directed type reachability graph for a monomorphised OxiIR [`Module`].
#[derive(Clone, Debug)]
pub struct TypeGraph {
    num_nodes: usize,
    words: usize,
    decl_count: usize,
    decl_ix: BTreeMap<String, usize>,
    decl_has_cyclic_attr: Vec<bool>,
    array_ix: BTreeMap<String, usize>,
    /// Bitset of nodes reachable from `u` in `>= 1` step.
    reach1: Vec<Vec<u64>>,
    /// Bitset of nodes reachable from `u` in `>= 0` steps (reflexive-transitive).
    reach0: Vec<Vec<u64>>,
    /// Size budget exceeded: only `TOP` and `STR` exist (see [`TypeGraph::conservative`]).
    conservative: bool,
}

/// Most graph nodes (declared types + array types + 2): two reach matrices of 8 MiB each.
pub const MAX_GRAPH_NODES: usize = 8192;
/// Most `u64` words of one per-function drop summary table (functions x words), 16 MiB.
pub const MAX_SUMMARY_WORDS: usize = 1 << 21;

/// Strip outer `Ty::Opt` wrappers (nullability does not change heap object identity).
pub fn strip_opt(mut t: &Ty) -> &Ty {
    while let Ty::Opt(inner) = t {
        t = inner;
    }
    t
}

fn set_bit(bits: &mut [u64], idx: usize) {
    bits[idx / 64] |= 1u64 << (idx % 64);
}

fn has_bit(bits: &[u64], idx: usize) -> bool {
    (bits[idx / 64] >> (idx % 64)) & 1 != 0
}

fn decl_fields(kind: &TypeKind) -> Vec<&Field> {
    match kind {
        TypeKind::Struct { fields } => fields.iter().collect(),
        TypeKind::Closure { captures } => captures.iter().collect(),
        TypeKind::Union { variants } => variants.iter().flat_map(|v| v.fields.iter()).collect(),
    }
}

impl TypeGraph {
    /// Build the type reachability graph for `m`.
    ///
    /// Deterministic: iterates declarations and types in module/canonical order
    /// using `Vec` and `BTreeMap`.
    pub fn build(m: &Module) -> TypeGraph {
        let decl_count = m.types.len();
        let mut decl_ix = BTreeMap::new();
        let mut decl_has_cyclic_attr = Vec::with_capacity(decl_count);
        for (i, t) in m.types.iter().enumerate() {
            decl_ix.insert(t.name.clone(), i);
            decl_has_cyclic_attr.push(t.attrs.iter().any(|a| a.name == "cyclic"));
        }

        // Collect all array element types appearing anywhere in the module in
        // deterministic traversal order.
        let mut array_elems: Vec<Ty> = Vec::new();
        let mut array_ix: BTreeMap<String, usize> = BTreeMap::new();
        let mut steps = 0usize;
        let base_array = 2 + decl_count;

        let mut visit = |t: &Ty| {
            collect_arrays(
                t,
                base_array,
                &mut array_elems,
                &mut array_ix,
                &mut steps,
                0,
            );
        };

        for t in &m.types {
            for f in decl_fields(&t.kind) {
                visit(&f.ty);
            }
        }
        for i in &m.imports {
            for p in i.sig.params.iter().chain(i.sig.rets.iter()) {
                visit(p);
            }
        }
        for g in &m.globals {
            visit(&g.ty);
        }
        for f in &m.funcs {
            for v in &f.values {
                visit(&v.ty);
            }
            for r in &f.rets {
                visit(r);
            }
        }

        let num_nodes = base_array + array_elems.len();
        let words = num_nodes.div_ceil(64).max(1);
        // BA-P2c-01: the reach sets are `num_nodes` squared bits and the optimiser keeps two
        // bitsets per function; past the budget use the conservative graph (every managed type
        // but `str` is `TOP`, nothing is acyclic but what has no pointers).
        if num_nodes > MAX_GRAPH_NODES || m.funcs.len().saturating_mul(words) > MAX_SUMMARY_WORDS {
            return Self::conservative(decl_count, decl_ix, decl_has_cyclic_attr);
        }
        let mut edges: Vec<Vec<usize>> = vec![Vec::new(); num_nodes];

        // TOP (0) can reach everything, handled directly during closure.
        // STR (1) is a leaf with no outgoing edges.

        // Declared types (struct, closure env, union).
        for (i, t) in m.types.iter().enumerate() {
            let u = 2 + i;
            for f in decl_fields(&t.kind) {
                if let Some(v) = resolve_node(&f.ty, &decl_ix, &array_ix) {
                    edges[u].push(v.0);
                }
            }
            edges[u].sort_unstable();
            edges[u].dedup();
        }

        // Array types: [elem] -> elem.
        for (k, elem) in array_elems.iter().enumerate() {
            let u = base_array + k;
            if let Some(v) = resolve_node(elem, &decl_ix, &array_ix) {
                edges[u].push(v.0);
            }
        }

        // Compute `reach1` (reachable in >= 1 step) and `reach0` (>= 0 steps).
        let mut reach1 = vec![vec![0u64; words]; num_nodes];
        let mut reach0 = vec![vec![0u64; words]; num_nodes];

        // Set all bits in a word slice for `0..num_nodes`.
        let set_all = |bits: &mut [u64]| {
            for b in bits.iter_mut() {
                *b = u64::MAX;
            }
            let rem = num_nodes % 64;
            if rem != 0 {
                let last = bits.len() - 1;
                bits[last] = (1u64 << rem) - 1;
            }
        };

        set_all(&mut reach1[NodeId::TOP.0]);
        set_all(&mut reach0[NodeId::TOP.0]);

        let mut stack = Vec::new();
        for u in 1..num_nodes {
            stack.clear();
            for &v in &edges[u] {
                if !has_bit(&reach1[u], v) {
                    set_bit(&mut reach1[u], v);
                    stack.push(v);
                }
            }
            while let Some(w) = stack.pop() {
                if w == NodeId::TOP.0 {
                    set_all(&mut reach1[u]);
                    break;
                }
                for &nxt in &edges[w] {
                    if !has_bit(&reach1[u], nxt) {
                        set_bit(&mut reach1[u], nxt);
                        stack.push(nxt);
                    }
                }
            }
            reach0[u].copy_from_slice(&reach1[u]);
            set_bit(&mut reach0[u], u);
        }

        TypeGraph {
            num_nodes,
            words,
            decl_count,
            decl_ix,
            decl_has_cyclic_attr,
            array_ix,
            reach1,
            reach0,
            conservative: false,
        }
    }

    /// The graph used past the size budget: only `TOP` (reaches everything, itself included) and
    /// the `str` leaf. Every query answers conservatively and in constant memory.
    fn conservative(decl_count: usize, decl_ix: BTreeMap<String, usize>, decl_has_cyclic_attr: Vec<bool>) -> TypeGraph {
        TypeGraph {
            num_nodes: 2,
            words: 1,
            decl_count,
            decl_ix,
            decl_has_cyclic_attr,
            array_ix: BTreeMap::new(),
            reach1: vec![vec![0b11], vec![0]],
            reach0: vec![vec![0b11], vec![0b10]],
            conservative: true,
        }
    }

    /// True if the module exceeded the size budget and the graph is the conservative one.
    pub fn is_conservative(&self) -> bool {
        self.conservative
    }

    /// Number of nodes in the graph (including `TOP` and `STR`).
    pub fn num_nodes(&self) -> usize {
        self.num_nodes
    }

    /// Number of `u64` words per reachability bitset.
    pub fn words(&self) -> usize {
        self.words
    }

    /// Resolve a managed type to its [`NodeId`], or `None` for unmanaged scalars.
    /// Unknown `Ref`s, `Fn` closures, and unindexed arrays map to [`NodeId::TOP`].
    pub fn node_of_ty(&self, ty: &Ty) -> Option<NodeId> {
        let s = strip_opt(ty);
        if !s.is_managed() {
            return None;
        }
        Some(match s {
            Ty::Str => NodeId::STR,
            Ty::Ref(_) if self.conservative => NodeId::TOP,
            Ty::Ref(name) => self
                .decl_ix
                .get(name)
                .map_or(NodeId::TOP, |&i| NodeId(2 + i)),
            Ty::Array(elem) => {
                let k = ty_text(&elem.erased());
                self.array_ix.get(&k).copied().map_or(NodeId::TOP, NodeId)
            }
            Ty::Fn(_) => NodeId::TOP,
            _ => NodeId::TOP,
        })
    }

    /// Reflexive-transitive reachable bitset for `node` (`>= 0` steps).
    pub fn reach_set(&self, node: NodeId) -> &[u64] {
        &self.reach0[node.0]
    }

    /// True if `from` can reach `target` in `>= 0` steps (so releasing an object
    /// of type `from` may drop an object of type `target`).
    pub fn can_reach_node(&self, from: NodeId, target: NodeId) -> bool {
        has_bit(&self.reach0[from.0], target.0)
    }

    /// True if releasing a value of type `from` can transitively drop an object
    /// of type `target`. Unmanaged types never drop managed objects.
    pub fn can_reach_ty(&self, from: &Ty, target: &Ty) -> bool {
        let Some(u) = self.node_of_ty(from) else {
            return false;
        };
        let Some(v) = self.node_of_ty(target) else {
            return false;
        };
        self.can_reach_node(u, v)
    }

    /// True if `decl` index `idx` can never participate in a reference cycle
    /// (neither self-reachable in `>= 1` step nor reaching `TOP`/closures, and
    /// not explicitly marked `#cyclic`).
    pub fn is_acyclic_decl(&self, idx: usize) -> bool {
        if self.conservative || idx >= self.decl_count || self.decl_has_cyclic_attr[idx] {
            return false;
        }
        let u = 2 + idx;
        !has_bit(&self.reach1[u], u) && !has_bit(&self.reach1[u], NodeId::TOP.0)
    }

    /// True if declared type `name` can never participate in a reference cycle.
    pub fn is_acyclic_decl_name(&self, name: &str) -> bool {
        self.decl_ix
            .get(name)
            .is_some_and(|&idx| self.is_acyclic_decl(idx))
    }

    /// True if array type `[elem]` can never participate in a reference cycle.
    pub fn is_acyclic_array(&self, elem: &Ty) -> bool {
        if !elem.is_managed() {
            return true;
        }
        let k = ty_text(&elem.erased());
        let Some(&u) = self.array_ix.get(&k) else {
            return false;
        };
        !has_bit(&self.reach1[u], u) && !has_bit(&self.reach1[u], NodeId::TOP.0)
    }

    /// True if values of `ty` can never participate in a reference cycle.
    pub fn is_acyclic_ty(&self, ty: &Ty) -> bool {
        let s = strip_opt(ty);
        if !s.is_managed() {
            return true;
        }
        match s {
            Ty::Str => true,
            Ty::Ref(name) => self.is_acyclic_decl_name(name),
            Ty::Array(elem) => self.is_acyclic_array(elem),
            Ty::Fn(_) => false,
            _ => false,
        }
    }
}

fn collect_arrays(
    t: &Ty,
    base_array: usize,
    elems: &mut Vec<Ty>,
    array_ix: &mut BTreeMap<String, usize>,
    steps: &mut usize,
    depth: u32,
) {
    if depth > MAX_TYPE_DEPTH || *steps > MAX_VISIT_STEPS {
        return;
    }
    *steps += 1;
    match t {
        Ty::Array(e) => {
            let k = ty_text(&e.erased());
            if let std::collections::btree_map::Entry::Vacant(ent) = array_ix.entry(k) {
                let id = base_array + elems.len();
                ent.insert(id);
                elems.push((**e).clone());
            }
            collect_arrays(e, base_array, elems, array_ix, steps, depth + 1);
        }
        Ty::Opt(i) => collect_arrays(i, base_array, elems, array_ix, steps, depth + 1),
        Ty::Fn(sig) => {
            for p in sig.params.iter().chain(sig.rets.iter()) {
                collect_arrays(p, base_array, elems, array_ix, steps, depth + 1);
            }
        }
        _ => {}
    }
}

fn resolve_node(
    t: &Ty,
    decl_ix: &BTreeMap<String, usize>,
    array_ix: &BTreeMap<String, usize>,
) -> Option<NodeId> {
    let s = strip_opt(t);
    if !s.is_managed() {
        return None;
    }
    Some(match s {
        Ty::Str => NodeId::STR,
        Ty::Ref(name) => decl_ix.get(name).map_or(NodeId::TOP, |&i| NodeId(2 + i)),
        Ty::Array(elem) => {
            let k = ty_text(&elem.erased());
            array_ix.get(&k).copied().map_or(NodeId::TOP, NodeId)
        }
        Ty::Fn(_) => NodeId::TOP,
        _ => NodeId::TOP,
    })
}
