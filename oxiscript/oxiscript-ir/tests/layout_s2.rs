//! 8.IR2 slice S2: `layout::order` and the switch plan (the block layout moved here from `oxiscript-wasm`).
use oxiscript_ir::layout::{self, BrIfShape, SwitchPlan};
use oxiscript_ir::{parse_module, Func};

fn func(text: &str) -> Func {
    parse_module(text).expect("parses").funcs.into_iter().next().expect("one function")
}

fn names(f: &Func, order: &[oxiscript_ir::BlockId]) -> Vec<String> {
    order.iter().map(|b| f.blocks[b.0 as usize].label.clone()).collect()
}

#[test]
fn counted_loop_order() {
    let f = func(include_str!("programs/loop.oxir"));
    let l = layout::layout(&f).expect("reducible");
    let order = layout::order(&f, &l).expect("shallow");
    // entry, then the loop header, its body and the exit (the exit is a merge of the loop's `br_if`)
    let n = names(&f, &order);
    assert_eq!(n[0], "entry");
    assert!(n.contains(&"loop".to_string()) && n.contains(&"body".to_string()) && n.contains(&"exit".to_string()));
    let mut sorted = n.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), n.len(), "every block once: {n:?}");
}

#[test]
fn diamond_orders_the_arm_before_the_merge() {
    let f = func(
        "oxiir 1\nmodule \"d\"\nexport func @f(%c: bool) -> i32 {\nentry:\n  br_if %c, a(), b()\na:\n  %x: i32 = const 1\n  br m(%x)\nb:\n  %y: i32 = const 2\n  br m(%y)\nm(%r: i32):\n  ret %r\n}\n",
    );
    let l = layout::layout(&f).expect("reducible");
    let order = layout::order(&f, &l).expect("shallow");
    let n = names(&f, &order);
    assert_eq!(n[0], "entry");
    assert_eq!(n.last().map(String::as_str), Some("m"), "the merge comes last: {n:?}");
    assert_eq!(n.len(), 4);
    assert!(matches!(layout::brif_shape(&l.cfg, 0, &target(&f, 0, 0), &target(&f, 0, 1)), BrIfShape::IfThen | BrIfShape::IfElse));
}

fn target(f: &Func, block: usize, which: usize) -> oxiscript_ir::Target {
    match &f.blocks[block].term {
        oxiscript_ir::Terminator::BrIf { then, els, .. } => {
            if which == 0 {
                then.clone()
            } else {
                els.clone()
            }
        }
        _ => panic!("not a br_if"),
    }
}

#[test]
fn dense_switch_is_a_table_and_forces_its_targets() {
    let m = parse_module(include_str!("programs/loop.oxir")).expect("parses");
    let g = m.funcs.iter().find(|g| g.name == "classify").expect("classify");
    let l = layout::layout(g).expect("reducible");
    // three cases -1, 0, 1: range 3 <= 4 * 3, so a table
    assert!(matches!(l.plans[0], Some(SwitchPlan::Table { min: -1, max: 1 })), "{:?}", l.plans[0]);
    for (b, forced) in l.cfg.forced.iter().enumerate().skip(1) {
        assert!(forced, "target {b} must be a label");
    }
    let order = layout::order(g, &l).expect("shallow");
    assert_eq!(order.len(), g.blocks.len());
}
