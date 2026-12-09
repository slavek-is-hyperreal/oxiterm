//! Stage 8.Perf.2c: unit tests for `TypeGraph` reachability, `acyclic`,
//! and type-graph-aware R2 (`dangerous`) in `opt::optimize`.

use std::fmt::Write as _;
use oxiscript_ir::type_graph::{NodeId, TypeGraph};
use oxiscript_ir::{opt, parse_module, print_module, verify_ok, Module, Ty};

fn ir(src: &str) -> Module {
    let m = parse_module(src).unwrap_or_else(|e| panic!("parse failed: {e}\n{src}"));
    verify_ok(&m).unwrap_or_else(|e| panic!("verify failed: {e}\n{src}"));
    m
}

// ------------------------------------------------------------------ TypeGraph: acyclic & reachability

#[test]
fn graph_acyclic_and_cycles_through_fields_arrays_unions() {
    let m = ir(r#"oxiir 1
module "tg"

type Pt = struct { x: f64, y: f64 }
type BoxStr = struct { s: str, p: ref Pt }
type Node = struct { val: i32, next: ref Node? }
type CycA = struct { b: ref CycB? }
type CycB = struct { a: ref CycA? }
type Outer = struct { n: ref Node }
type Tree = union { Leaf { v: i32 }, Branch { left: ref Tree, right: ref Tree } }
type AcyUnion = union { One { s: str }, Two { p: ref Pt } }
type ArrCycle = struct { kids: [ref ArrCycle] }
type Manual #cyclic = struct { x: i32 }

func @use(%a: [str], %b: [ref Node?], %c: [ref ArrCycle]) -> void {
entry:
  ret
}
"#);
    let tg = TypeGraph::build(&m);

    assert!(tg.is_acyclic_decl_name("Pt"));
    assert!(tg.is_acyclic_decl_name("BoxStr"));
    assert!(!tg.is_acyclic_decl_name("Node"));
    assert!(!tg.is_acyclic_decl_name("CycA"));
    assert!(!tg.is_acyclic_decl_name("CycB"));
    // Outer points to cyclic Node, but Node cannot reach Outer.
    assert!(tg.is_acyclic_decl_name("Outer"));
    assert!(!tg.is_acyclic_decl_name("Tree"));
    assert!(tg.is_acyclic_decl_name("AcyUnion"));
    assert!(!tg.is_acyclic_decl_name("ArrCycle"));
    assert!(!tg.is_acyclic_decl_name("Manual"));

    // Arrays: [str] and [ref Node?] are acyclic; [ref ArrCycle] is cyclic.
    assert!(tg.is_acyclic_array(&Ty::Str));
    assert!(tg.is_acyclic_array(&Ty::Opt(Box::new(Ty::Ref("Node".into())))));
    assert!(!tg.is_acyclic_array(&Ty::Ref("ArrCycle".into())));

    // Reachability queries
    let ty_pt = Ty::Ref("Pt".into());
    let ty_box = Ty::Ref("BoxStr".into());
    let ty_node = Ty::Ref("Node".into());
    let ty_outer = Ty::Ref("Outer".into());
    let ty_arr_node = Ty::Array(Box::new(Ty::Opt(Box::new(Ty::Ref("Node".into())))));

    assert!(tg.can_reach_ty(&ty_box, &Ty::Str));
    assert!(tg.can_reach_ty(&ty_box, &ty_pt));
    assert!(!tg.can_reach_ty(&ty_pt, &ty_box));
    assert!(!tg.can_reach_ty(&ty_node, &ty_arr_node));
    assert!(tg.can_reach_ty(&ty_arr_node, &ty_node));
    assert!(tg.can_reach_ty(&ty_outer, &ty_node));
    assert!(!tg.can_reach_ty(&ty_node, &ty_outer));
    // Scalars never reach managed types.
    assert!(!tg.can_reach_ty(&Ty::I32, &ty_pt));
    assert!(!tg.can_reach_ty(&ty_pt, &Ty::I32));
}

#[test]
fn graph_closures_and_monomorphised_generics() {
    // Closures are treated conservatively (Ty::Fn -> TOP, reaches everything).
    // Monomorphised generic instantiations (Box_i32 vs Box_Node vs Box_Fn) are distinct.
    let m = ir(r#"oxiir 1
module "closures_generics"

type Box_i32 = struct { v: i32 }
type Node = struct { next: ref Node? }
type Box_Node = struct { v: ref Node }
type Box_Fn = struct { cb: fn(i32) -> i32 }
type EnvScalar = closure { k: i32 }
type EnvStr = closure { s: str }
type EnvFn = closure { f: fn(i32) -> i32 }
type EnvViaStruct = closure { b: ref Box_Fn }

func @f(%arr: [fn(i32) -> i32]) -> void {
entry:
  ret
}
"#);
    let tg = TypeGraph::build(&m);

    assert!(tg.is_acyclic_decl_name("Box_i32"));
    assert!(tg.is_acyclic_decl_name("Box_Node"));
    assert!(!tg.is_acyclic_decl_name("Box_Fn"));
    assert!(tg.is_acyclic_decl_name("EnvScalar"));
    assert!(tg.is_acyclic_decl_name("EnvStr"));
    assert!(!tg.is_acyclic_decl_name("EnvFn"));
    assert!(!tg.is_acyclic_decl_name("EnvViaStruct"));
    assert!(!tg.is_acyclic_array(&Ty::Fn(Box::new(oxiscript_ir::Sig {
        params: vec![Ty::I32],
        rets: vec![Ty::I32],
    }))));

    let ty_fn = Ty::Fn(Box::new(oxiscript_ir::Sig {
        params: vec![Ty::I32],
        rets: vec![Ty::I32],
    }));
    let ty_box_i32 = Ty::Ref("Box_i32".into());
    let ty_box_node = Ty::Ref("Box_Node".into());
    let ty_box_fn = Ty::Ref("Box_Fn".into());
    let ty_node = Ty::Ref("Node".into());

    // Box_i32 and Box_Node are disjoint from each other and cannot reach closures.
    assert!(!tg.can_reach_ty(&ty_box_i32, &ty_box_node));
    assert!(!tg.can_reach_ty(&ty_box_i32, &ty_fn));
    assert!(!tg.can_reach_ty(&ty_node, &ty_fn));
    // Box_Fn and EnvViaStruct reach TOP -> can reach everything.
    assert!(tg.can_reach_ty(&ty_box_fn, &ty_box_i32));
    assert!(tg.can_reach_ty(&ty_box_fn, &ty_node));
    assert!(tg.can_reach_ty(&Ty::Ref("EnvViaStruct".into()), &ty_box_i32));
    assert!(tg.can_reach_ty(&ty_fn, &ty_box_i32));
}

#[test]
fn graph_unknown_interface_or_type_is_conservative_top() {
    // Unverified IR referencing an unknown interface/type name maps to TOP.
    let m = parse_module(
        r#"oxiir 1
module "unknown"
type Known = struct { x: i32 }
type Holder = struct { iface: ref UnknownInterface }
"#,
    )
    .unwrap();
    let tg = TypeGraph::build(&m);
    assert!(tg.is_acyclic_decl_name("Known"));
    assert!(!tg.is_acyclic_decl_name("Holder"));
    assert_eq!(tg.node_of_ty(&Ty::Ref("UnknownInterface".into())), Some(NodeId::TOP));
    assert!(tg.can_reach_ty(&Ty::Ref("Holder".into()), &Ty::Ref("Known".into())));
    assert!(!tg.can_reach_ty(&Ty::Ref("Known".into()), &Ty::Ref("Holder".into())));
}

#[test]
fn graph_all_cycle_mechanisms_are_not_acyclic() {
    let m = ir(r#"oxiir 1
module "cycle_kinds"

; 1. Direct array cycle: N has N[]
type N = struct { kids: [ref N] }

; 2. Mutual array cycle: N2 has M[], M has N2
type N2 = struct { ms: [ref M] }
type M = struct { n: ref N2 }

; 3. Nested array cycle: NestedArr has [[NestedArr]]
type NestedArr = struct { grid: [[ref NestedArr]] }

; 4. Optional wrappers around cyclic/array/fn types
type OptWrap = struct { opt_arr: [ref OptWrap]?, arr_opt: [ref OptWrap?] }
type OptFnArr = struct { cbs: [(fn() -> void)?] }

; 5. Union cycles (direct field, array field, indirect via struct)
type UnionArr = union { Empty, Node { kids: [ref UnionArr] } }
type UnionIndir = union { Leaf, Link { h: ref UnionHolder } }
type UnionHolder = struct { u: ref UnionIndir? }

; 6. Closure env capturing cyclic or closure-bearing type
type NodeWithFn = struct { cb: (fn() -> void)? }
type EnvToNodeWithFn = closure { n: ref NodeWithFn }
type EnvCyclic = closure { n: ref N2 }
type EnvClosureArr = closure { fns: [fn() -> void] }

; 7. Monomorphised generic cycle: GenNode <-> Box_GenNode, while Box_i32 stays acyclic
type GenNode = struct { box: ref Box_GenNode }
type Box_GenNode = struct { items: [ref GenNode] }
type Box_i32 = struct { items: [i32] }

func @keep_types(%a: [ref OptWrap?], %b: [(fn() -> void)?], %c: [[ref NestedArr]]) -> void {
entry:
  ret
}
"#);
    let tg = TypeGraph::build(&m);

    // Direct and mutual array cycles
    assert!(!tg.is_acyclic_decl_name("N"));
    assert!(!tg.is_acyclic_array(&Ty::Ref("N".into())));
    assert!(!tg.is_acyclic_decl_name("N2"));
    assert!(!tg.is_acyclic_decl_name("M"));
    assert!(!tg.is_acyclic_array(&Ty::Ref("M".into())));

    // Nested arrays
    assert!(!tg.is_acyclic_decl_name("NestedArr"));
    assert!(!tg.is_acyclic_array(&Ty::Ref("NestedArr".into())));
    assert!(!tg.is_acyclic_array(&Ty::Array(Box::new(Ty::Ref("NestedArr".into())))));

    // Optionals
    assert!(!tg.is_acyclic_decl_name("OptWrap"));
    assert!(!tg.is_acyclic_array(&Ty::Opt(Box::new(Ty::Ref("OptWrap".into())))));
    assert!(!tg.is_acyclic_decl_name("OptFnArr"));
    assert!(!tg.is_acyclic_array(&Ty::Opt(Box::new(Ty::Fn(Box::new(oxiscript_ir::Sig {
        params: vec![],
        rets: vec![],
    }))))));

    // Unions
    assert!(!tg.is_acyclic_decl_name("UnionArr"));
    assert!(!tg.is_acyclic_array(&Ty::Ref("UnionArr".into())));
    assert!(!tg.is_acyclic_decl_name("UnionIndir"));
    assert!(!tg.is_acyclic_decl_name("UnionHolder"));

    // Closures: NodeWithFn, EnvToNodeWithFn, and EnvClosureArr reach TOP (not acyclic);
    // EnvCyclic only points into non-fn cycle N2 -> acyclic wrapper over cyclic N2.
    assert!(!tg.is_acyclic_decl_name("NodeWithFn"));
    assert!(!tg.is_acyclic_decl_name("EnvToNodeWithFn"));
    assert!(tg.is_acyclic_decl_name("EnvCyclic"));
    assert!(!tg.is_acyclic_decl_name("EnvClosureArr"));

    // Monomorphised generic cycle vs acyclic specialisation
    assert!(!tg.is_acyclic_decl_name("GenNode"));
    assert!(!tg.is_acyclic_decl_name("Box_GenNode"));
    assert!(!tg.is_acyclic_array(&Ty::Ref("GenNode".into())));
    assert!(tg.is_acyclic_decl_name("Box_i32"));
    assert!(tg.is_acyclic_array(&Ty::I32));
}

// ------------------------------------------------------------------ opt: positive elisions

#[test]
fn opt_marks_acyclic_decls_and_verifies() {
    let mut m = ir(r#"oxiir 1
module "mark"
type Pt = struct { x: i32 }
type BoxStr = struct { s: str, p: ref Pt }
type Node = struct { next: ref Node? }
type HasFn = struct { f: fn() -> void }
type KeepCyclic #cyclic = struct { x: i32 }
"#);
    opt::optimize(&mut m, 1);
    assert_eq!(verify_ok(&m), Ok(()));
    let has_acyclic = |name: &str| {
        m.type_decl(name)
            .unwrap()
            .attrs
            .iter()
            .any(|a| a.name == "acyclic")
    };
    assert!(has_acyclic("Pt"));
    assert!(has_acyclic("BoxStr"));
    assert!(!has_acyclic("Node"));
    assert!(!has_acyclic("HasFn"));
    assert!(!has_acyclic("KeepCyclic"));
}

#[test]
fn opt_elides_towers_piles_borrow_across_array_set_and_field_set() {
    let mut m = ir(r#"oxiir 1
module "towers_like"

type Disk = struct { size: i32, next: ref Disk? }
type Towers = struct { piles: [ref Disk?] }

func @pop(%t: ref Towers, %pile: i32) -> ref Disk? {
entry:
  %piles: [ref Disk?] = getfield Towers.piles %t
  retain %piles
  %top_opt: ref Disk? = array.get %piles, %pile
  release %piles
  %is_n: bool = is_null %top_opt
  br_if %is_n, empty(), non_empty()
empty:
  %nl: ref Disk? = null
  ret %nl
non_empty:
  %top: ref Disk = unopt %top_opt
  retain %top
  %piles2: [ref Disk?] = getfield Towers.piles %t
  retain %piles2
  %next: ref Disk? = getfield Disk.next %top
  retain %next
  array.set %piles2, %pile, %next
  release %piles2
  %nl2: ref Disk? = null
  setfield Disk.next %top, %nl2
  %res: ref Disk? = opt %top
  ret %res
}
"#);
    let st = opt::optimize(&mut m, 1);
    assert_eq!(st.funcs_skipped, 0);
    assert_eq!(opt::check_module(&m), Vec::<String>::new());
    assert_eq!(verify_ok(&m), Ok(()));
    let text = print_module(&m);
    assert_eq!(text.matches("retain %piles").count(), 0, "{text}");
    assert_eq!(text.matches("release %piles").count(), 0, "{text}");
}

#[test]
fn opt_elides_borrow_across_disjoint_store_global_release_pop_and_calls() {
    let mut m = ir(r#"oxiir 1
module "disjoint"

type Disk = struct { size: i32 }
type Other = struct { s: str }
type Holder = struct { d: ref Disk, o: ref Other }

global @g_str : str?

func @drop_other(%o: own ref Other) -> i32 {
entry:
  release %o
  %z: i32 = const 1
  ret %z
}

func @caller_helper(%o: own ref Other) -> i32 {
entry:
  %r: i32 = call @drop_other(%o)
  ret %r
}

func @test(%h: ref Holder, %o: own ref Other, %arr: [str], %s: str) -> i32 {
entry:
  %d: ref Disk = getfield Holder.d %h
  retain %d
  retain %o
  setfield Holder.o %h, %o
  retain %s
  %so: str? = opt %s
  global.set @g_str, %so
  %popped: str = array.pop %arr
  release %popped
  %c: i32 = call @caller_helper(%o)
  %sz: i32 = getfield Disk.size %d
  release %d
  %sum: i32 = add %sz, %c
  ret %sum
}
"#);
    let st = opt::optimize(&mut m, 1);
    assert_eq!(st.funcs_skipped, 0);
    assert_eq!(opt::check_module(&m), Vec::<String>::new());
    let text = print_module(&m);
    assert_eq!(text.matches("retain %d").count(), 0, "{text}");
    assert_eq!(text.matches("release %d").count(), 0, "{text}");
}

#[test]
fn opt_post_order_removes_inner_callee_pair_then_caller_pair() {
    let mut m = ir(r#"oxiir 1
module "postorder"

type Elem = struct { v: i32, next: ref Elem? }
type Box = struct { e: ref Elem }

func @leaf_read(%e: ref Elem) -> i32 {
entry:
  retain %e
  %v: i32 = getfield Elem.v %e
  release %e
  ret %v
}

func @caller(%b: ref Box) -> i32 {
entry:
  %e: ref Elem = getfield Box.e %b
  retain %e
  %v: i32 = call @leaf_read(%e)
  %v2: i32 = getfield Elem.v %e
  release %e
  %sum: i32 = add %v, %v2
  ret %sum
}
"#);
    let st = opt::optimize(&mut m, 1);
    assert_eq!(st.funcs_skipped, 0);
    assert_eq!(opt::check_module(&m), Vec::<String>::new());
    assert_eq!(opt::count_rc(&m), (0, 0), "{}", print_module(&m));
}

/// BA-P2c-01: summaries of a recursive component are refreshed inside the component only. The pairs
/// in `@even`/`@odd` go first, so the caller's borrow across `@even` is elided; once one member
/// really drops `Elem` (`@odd2`), the caller keeps its pair.
#[test]
fn probe_p2c_01_recursive_component_summaries_stay_exact() {
    let src = |odd_body: &str| {
        format!(
            r#"oxiir 1
module "scc"

type Elem = struct {{ v: i32, next: ref Elem? }}
type Box = struct {{ e: ref Elem }}

func @even(%e: ref Elem, %b: ref Box, %n: i32) -> i32 {{
entry:
  retain %e
  %v: i32 = getfield Elem.v %e
  release %e
  %z: i32 = const 0
  %c: bool = le %n, %z
  br_if %c, done(), more()
done:
  ret %v
more:
  %one: i32 = const 1
  %m: i32 = sub %n, %one
  %r: i32 = call @odd(%e, %b, %m)
  ret %r
}}

func @odd(%e: ref Elem, %b: ref Box, %n: i32) -> i32 {{
entry:
{odd_body}
  %r: i32 = call @even(%e, %b, %n)
  ret %r
}}

func @caller(%b: ref Box) -> i32 {{
entry:
  %e: ref Elem = getfield Box.e %b
  retain %e
  %k: i32 = const 3
  %v: i32 = call @even(%e, %b, %k)
  %v2: i32 = getfield Elem.v %e
  release %e
  %sum: i32 = add %v, %v2
  ret %sum
}}
"#
        )
    };
    let pair = "  retain %e\n  %w: i32 = getfield Elem.v %e\n  release %e";
    let mut m = ir(&src(pair));
    opt::optimize(&mut m, 1);
    assert_eq!(opt::check_module(&m), Vec::<String>::new());
    assert_eq!(opt::count_rc(&m), (0, 0), "{}", print_module(&m));

    let drop = "  %e2: ref Elem = alloc Elem\n  %nl: ref Elem? = null\n  setfield.init Elem.next %e2, %nl\n  setfield Box.e %b, %e2";
    let mut m = ir(&src(drop));
    opt::optimize(&mut m, 1);
    assert_eq!(opt::check_module(&m), Vec::<String>::new());
    let caller = print_module(&m);
    let caller = &caller[caller.find("func @caller").unwrap()..];
    assert!(caller.contains("retain %e") && caller.contains("release %e"), "{caller}");
}

/// BA-P2c-01: past the size budget the type graph is the conservative one (constant memory): no
/// declared type is acyclic and a borrow across a release of an unrelated type is kept.
#[test]
fn probe_p2c_01_huge_module_uses_the_conservative_graph() {
    let mut src = String::from("oxiir 1\nmodule \"huge\"\n\ntype Elem = struct { v: i32, next: ref Elem? }\ntype Box = struct { e: ref Elem }\ntype Other = struct { s: str }\n");
    for k in 0..oxiscript_ir::type_graph::MAX_GRAPH_NODES {
        writeln!(src, "type T{k} = struct {{ s: str }}").unwrap();
    }
    src.push_str(
        "
func @f(%b: ref Box, %o: own ref Other) -> i32 {
entry:
  %e: ref Elem = getfield Box.e %b
  retain %e
  release %o
  %v: i32 = getfield Elem.v %e
  release %e
  ret %v
}
",
    );
    let mut m = ir(&src);
    let tg = TypeGraph::build(&m);
    assert!(tg.is_conservative());
    assert!(!tg.is_acyclic_decl_name("T0"));
    assert!(!tg.is_acyclic_decl_name("Other"));
    assert!(tg.can_reach_ty(&Ty::Ref("Other".into()), &Ty::Ref("Elem".into())));
    assert!(!tg.can_reach_ty(&Ty::Str, &Ty::Ref("Elem".into())));
    opt::optimize(&mut m, 1);
    assert_eq!(opt::check_module(&m), Vec::<String>::new());
    assert_eq!(opt::count_rc(&m), (1, 2), "{}", &print_module(&m)[print_module(&m).len().saturating_sub(400)..]);
    assert!(!m.types.iter().any(|t| t.attrs.iter().any(|a| a.name == "acyclic")));
}

// ------------------------------------------------------------------ opt: negative (must keep pair!)

#[test]
fn opt_keeps_borrow_when_call_or_store_can_drop_via_alias_or_wrapper() {
    // 1. Transitive call drops Wrapper which reaches Item -> must KEEP Item borrow pair.
    // 2. ArraySet on [ArrCyc] where ArrCyc reaches [ArrCyc] -> must KEEP [ArrCyc] borrow pair.
    // 3. ArrayPop on [Wrapper] where Wrapper reaches Item -> must KEEP Item borrow pair.
    // 4. GlobalSet of Wrapper -> must KEEP Item borrow pair.
    // 5. CallClosure in window -> must KEEP borrow pair.
    // 6. SetField of Ty::Fn while borrowing Item -> must KEEP Item borrow pair.
    let m = ir(r#"oxiir 1
module "neg"

type Item = struct { v: i32 }
type Wrapper = struct { item: ref Item }
type Box = struct { item: ref Item, f: fn() -> void }
type ArrCyc = struct { kids: [ref ArrCyc] }

global @g_wrap : ref Wrapper?

func @inner_drop(%w: own ref Wrapper) -> void {
entry:
  release %w
  ret
}

func @outer_drop(%w: own ref Wrapper) -> void {
entry:
  call @inner_drop(%w)
  ret
}

func @neg_call(%b: ref Box, %w: own ref Wrapper) -> i32 {
entry:
  %it: ref Item = getfield Box.item %b
  retain %it
  call @outer_drop(%w)
  %v: i32 = getfield Item.v %it
  release %it
  ret %v
}

func @neg_wrapper_store(%w: ref Wrapper, %b: ref Box, %other: own ref Wrapper) -> i32 {
entry:
  %it: ref Item = getfield Box.item %b
  retain %it
  %wo: ref Wrapper? = opt %other
  global.set @g_wrap, %wo
  %v: i32 = getfield Item.v %it
  release %it
  ret %v
}

func @neg_wrapper_pop(%b: ref Box, %arr: [ref Wrapper]) -> i32 {
entry:
  %it: ref Item = getfield Box.item %b
  retain %it
  %pop: ref Wrapper = array.pop %arr
  release %pop
  %v: i32 = getfield Item.v %it
  release %it
  ret %v
}

func @neg_arr_cycle(%a: ref ArrCyc, %other: own ref ArrCyc, %idx: i32) -> i32 {
entry:
  %kids: [ref ArrCyc] = getfield ArrCyc.kids %a
  retain %kids
  array.set %kids, %idx, %other
  %len: i32 = array.len %kids
  release %kids
  ret %len
}

func @neg_call_closure(%b: ref Box, %cb: fn() -> void) -> i32 {
entry:
  %it: ref Item = getfield Box.item %b
  retain %it
  call_closure %cb()
  %v: i32 = getfield Item.v %it
  release %it
  ret %v
}

func @neg_fn_store(%b: ref Box, %cb: own fn() -> void) -> i32 {
entry:
  %it: ref Item = getfield Box.item %b
  retain %it
  setfield Box.f %b, %cb
  %v: i32 = getfield Item.v %it
  release %it
  ret %v
}
"#);
    let mut o = m.clone();
    let st = opt::optimize(&mut o, 1);
    assert_eq!(st.funcs_skipped, 0);
    assert_eq!(opt::check_module(&o), Vec::<String>::new());
    let text = print_module(&o);
    for fname in [
        "@neg_call",
        "@neg_wrapper_store",
        "@neg_wrapper_pop",
        "@neg_arr_cycle",
        "@neg_call_closure",
        "@neg_fn_store",
    ] {
        let sec = text.split(fname).nth(1).unwrap().split("\nfunc ").next().unwrap();
        assert!(
            sec.contains("retain %it") || sec.contains("retain %kids"),
            "{fname} dropped a required protection pair!\n{sec}"
        );
    }
}

#[test]
fn opt_array_push_cyclic_keeps_borrow_pair_while_acyclic_elides() {
    let mut m = ir(r#"oxiir 1
module "push_cycle"

type N = struct { kids: [ref N] }
type Item = struct { v: i32 }
type Holder = struct { items: [ref Item] }

func @push_cyclic(%a: ref N, %b: own ref N) -> i32 {
entry:
  %kids: [ref N] = getfield N.kids %a
  retain %kids
  array.push %kids, %b
  release %kids
  %z: i32 = const 1
  ret %z
}

func @push_acyclic(%h: ref Holder, %it: own ref Item) -> i32 {
entry:
  %items: [ref Item] = getfield Holder.items %h
  retain %items
  array.push %items, %it
  release %items
  %z: i32 = const 1
  ret %z
}
"#);
    let st = opt::optimize(&mut m, 1);
    assert_eq!(st.funcs_skipped, 0);
    assert_eq!(opt::check_module(&m), Vec::<String>::new());
    let text = print_module(&m);
    let cyc_sec = text.split("@push_cyclic").nth(1).unwrap().split("\nfunc ").next().unwrap();
    assert!(
        cyc_sec.contains("retain %kids") && cyc_sec.contains("release %kids"),
        "cyclic array.push dropped receiver borrow pair:\n{cyc_sec}"
    );
    let acy_sec = text.split("@push_acyclic").nth(1).unwrap();
    assert!(
        !acy_sec.contains("retain %items") && !acy_sec.contains("release %items"),
        "acyclic array.push kept unnecessary receiver borrow pair:\n{acy_sec}"
    );
}
