//! Block-entry profile of a plain module (stage 8.2b fuel calibration, slice 2: per-instruction-class calibration): which D-48 units an execution spends in
//! which instruction class, and what wasmi 2.0.3 charges for the same execution, replayed from its charging rule.
//!
//! Why this exists. wasmi does not charge per executed operator. Its translator keeps one `ConsumeFuel` site per
//! *region* (function body, `loop`, `if` then-part, `else`-part; a `block` creates none) and adds the cost of every
//! operator it visits to the innermost site, **whether or not execution ever reaches that operator**; the site is
//! executed once per region entry and starts at 1. The D-48 meter instead charges linear segments of executed
//! operators. [`instrument`] rewrites a module with one counter per straight-line segment (the module only gets mutable
//! `i64` globals appended and exported; nothing else changes), [`Plan`] says what each segment contains and which
//! region owns it, and [`Summary`] turns the segment counts into class units, region entries, and the wasmi fuel
//! the rule predicts. The replay must equal wasmi's measured fuel exactly; where it does not, the rule is incomplete.
//!
//! Rules replayed (wasmi 2.0.3, `src/engine/translator/func/`):
//! * `ConsumeFuel` sites: function entry (`mod.rs` `init_func_body_block`), `loop` header (`visit.rs` `visit_loop`, the
//!   label is pinned before the site, so every back edge pays again), `if` (`visit_if`, then-part, when the condition is
//!   not constant), `else` (`visit_else`).
//! * A site starts at 1 (`encoder.rs` `encode_consume_fuel_op`), then `bump_fuel_for_operator` (`mod.rs`) adds the
//!   operator cost of every visited operator to the innermost site (`fuel.rs` wrapper, before the reachability check),
//!   after a `loop`/`if`/`else` ends the enclosing region's site is current again (`stack/control.rs` `pop`).
//! * `fuel_for_zeroed_locals` = `ceil(declared locals / 8)` is added to the function site (`mod.rs` `bump_fuel_for_locals`).
//! * Default operator cost: 0 for `nop drop block loop unreachable return else end`, 1 for everything else (`costs.rs`).
//!
//! Not modelled (reported as the residual): constant-condition `if`, `if` with results and no `else`, bulk-memory
//! length charges (`len / 64`, equal to the meter's) and translation fuel.

use oxiscript_wasm::cost::{locals_entry_cost, op_cost};
use std::collections::HashMap;
use wasm_encoder::reencode::{self, Reencode};
use wasm_encoder::{ExportKind, ExportSection, Function, GlobalSection, GlobalType, Instruction, ValType};
use wasmparser::{Operator, Parser, Payload};

/// Instruction classes of the D-48 cost table, in report order. The last one, `locals_entry`, is the per-call
/// zeroing charge (`locals_entry_cost`), not an operator.
pub const CLASSES: [&str; 17] = [
    "alu_int",
    "alu_float",
    "int_div_rem",
    "float_heavy",
    "load",
    "store",
    "local_get",
    "local_set_tee",
    "const",
    "global",
    "branch",
    "call",
    "call_indirect",
    "return",
    "nop_drop",
    "memory_table_ops",
    "locals_entry",
];
pub const NC: usize = CLASSES.len();
const LOCALS_ENTRY: usize = NC - 1;

/// Kinds of wasmi `ConsumeFuel` region, in report order.
pub const REGIONS: [&str; 4] = ["function", "loop", "then", "else"];

/// Class of one operator (by variant name and D-48 cost).
pub fn classify(op: &Operator<'_>) -> usize {
    let dbg = format!("{op:?}");
    let name = dbg.split([' ', '{']).next().unwrap_or("");
    match name {
        "Call" | "ReturnCall" => 11,
        "CallIndirect" | "ReturnCallIndirect" => 12,
        "Return" => 13,
        "Nop" | "Drop" => 14,
        "LocalGet" => 6,
        "LocalSet" | "LocalTee" => 7,
        "GlobalGet" | "GlobalSet" => 9,
        "Br" | "BrIf" | "BrTable" | "If" | "Select" | "TypedSelect" | "Unreachable" => 10,
        _ if name.contains("Load") => 4,
        _ if name.contains("Store") => 5,
        _ if ["Memory", "Table", "Data", "Elem"].iter().any(|p| name.starts_with(p)) => 15,
        _ if name.ends_with("Const") => 8,
        _ => match op_cost(op) {
            2 => 2,
            3 => 3,
            _ if name.starts_with("F32") || name.starts_with("F64") => 1,
            _ => 0,
        },
    }
}

/// wasmi's default fuel for one operator (`engine/costs.rs` `default_cost!`).
pub fn wasmi_cost(op: &Operator<'_>) -> u64 {
    u64::from(!matches!(
        op,
        Operator::Nop | Operator::Drop | Operator::Block { .. } | Operator::Loop { .. } | Operator::Unreachable | Operator::Return | Operator::Else | Operator::End
    ))
}

/// One straight-line segment (`counter` executions each).
#[derive(Clone, Debug)]
pub struct Segment {
    /// D-48 units per class of one execution.
    pub class_units: [u64; NC],
    /// wasmi default operator costs of the operators in this segment (one execution).
    pub wasmi_ops: u64,
    /// Entry segment of a wasmi region: executed once per region entry.
    pub is_entry: bool,
    /// Index of its counter global, `None` when it costs nothing and is not a region entry.
    pub counter: Option<u32>,
}

/// One wasmi `ConsumeFuel` region.
#[derive(Clone, Debug)]
pub struct Region {
    pub kind: usize,
    /// Sum of wasmi default costs of every operator the translator charges to this region (executed or not).
    pub wasmi_ops: u64,
    /// The same operators priced by the D-48 table.
    pub d48_ops: u64,
    /// `ceil(declared locals / 8)`; only a function region has it.
    pub locals: u64,
    pub entry_segment: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub segments: Vec<Segment>,
    pub regions: Vec<Region>,
    /// Per defined function: operator index -> segment starting there.
    pub starts: Vec<HashMap<usize, usize>>,
    pub counters: u32,
}

#[derive(Clone, Copy)]
struct Open {
    /// The region current before this construct (restored at its `end`/`else`).
    parent: usize,
    /// Whether the construct created a region of its own (`loop`, live `if`, `else`).
    made: bool,
}

fn new_region(plan: &mut Plan, kind: usize, entry_segment: usize, locals: u64) -> usize {
    plan.regions.push(Region { kind, wasmi_ops: 0, d48_ops: 0, locals, entry_segment });
    plan.regions.len() - 1
}

fn new_segment(plan: &mut Plan, is_entry: bool) -> usize {
    plan.segments.push(Segment { class_units: [0; NC], wasmi_ops: 0, is_entry, counter: None });
    plan.segments.len() - 1
}

/// Segment and region bookkeeping of one function body.
fn plan_function(plan: &mut Plan, ops: &[Operator<'_>], declared_locals: u64) {
    let mut starts = HashMap::new();
    let seg0 = plan.segments.len();
    let mut owner = new_region(plan, 0, seg0, locals_entry_cost(declared_locals));
    let mut cur = new_segment(plan, true);
    starts.insert(0usize, cur);
    plan.segments[cur].class_units[LOCALS_ENTRY] = plan.regions[owner].locals;
    let mut stack: Vec<Open> = Vec::new();
    let mut dead = false;
    let mut dead_depth = 0usize;
    for (i, op) in ops.iter().enumerate() {
        let (w, d) = (wasmi_cost(op), op_cost(op));
        // The translator charges every visited operator to the current region, reachable or not.
        plan.regions[owner].wasmi_ops += w;
        plan.regions[owner].d48_ops += d;
        if !dead {
            let s = &mut plan.segments[cur];
            s.class_units[classify(op)] += d;
            s.wasmi_ops += w;
        }
        let mut boundary: Option<(usize, bool)> = None; // (new region kind or usize::MAX for a plain segment, entry?)
        match op {
            Operator::Block { .. } => {
                if dead {
                    dead_depth += 1;
                }
                stack.push(Open { parent: owner, made: false });
            }
            Operator::Loop { .. } | Operator::If { .. } => {
                if dead {
                    dead_depth += 1;
                    stack.push(Open { parent: owner, made: false });
                } else {
                    stack.push(Open { parent: owner, made: true });
                    boundary = Some((if matches!(op, Operator::Loop { .. }) { 1 } else { 2 }, true));
                }
            }
            Operator::Else => {
                if dead_depth == 0 {
                    let top = stack.last_mut().expect("else inside an if");
                    owner = top.parent;
                    top.made = true;
                    dead = false;
                    boundary = Some((3, true));
                }
            }
            Operator::End => {
                if dead_depth > 0 {
                    dead_depth -= 1;
                    stack.pop();
                } else if let Some(top) = stack.pop() {
                    owner = top.parent;
                    dead = false;
                    boundary = Some((usize::MAX, false));
                }
            }
            Operator::BrIf { .. } => boundary = Some((usize::MAX, false)),
            Operator::Br { .. } | Operator::BrTable { .. } | Operator::Return | Operator::Unreachable | Operator::ReturnCall { .. } | Operator::ReturnCallIndirect { .. } => {
                dead = true;
            }
            _ => {}
        }
        if let Some((kind, entry)) = boundary {
            if i + 1 < ops.len() {
                if kind != usize::MAX {
                    let at = plan.segments.len();
                    owner = new_region(plan, kind, at, 0);
                }
                cur = new_segment(plan, entry);
                starts.insert(i + 1, cur);
            }
        }
    }
    // Number the counters: entry segments and segments that cost something.
    for s in &mut plan.segments[seg0..] {
        if s.is_entry || s.wasmi_ops > 0 || s.class_units.iter().any(|u| *u > 0) {
            s.counter = Some(plan.counters);
            plan.counters += 1;
        }
    }
    plan.starts.push(starts);
}

/// Analyse every defined function of `wasm`.
pub fn plan(wasm: &[u8]) -> Result<Plan, String> {
    let mut p = Plan::default();
    for payload in Parser::new(0).parse_all(wasm) {
        if let Payload::CodeSectionEntry(body) = payload.map_err(|e| e.to_string())? {
            let mut declared = 0u64;
            for l in body.get_locals_reader().map_err(|e| e.to_string())? {
                declared += u64::from(l.map_err(|e| e.to_string())?.0);
            }
            let mut r = body.get_operators_reader().map_err(|e| e.to_string())?;
            let mut ops = Vec::new();
            while !r.eof() {
                ops.push(r.read().map_err(|e| e.to_string())?);
            }
            plan_function(&mut p, &ops, declared);
        }
    }
    Ok(p)
}

struct Rewriter<'p> {
    plan: &'p Plan,
    /// Index of the first counter global (all globals of the input module come first).
    base: u32,
    func: usize,
}

impl Reencode for Rewriter<'_> {
    type Error = std::convert::Infallible;

    fn parse_global_section(&mut self, globals: &mut GlobalSection, section: wasmparser::GlobalSectionReader<'_>) -> Result<(), reencode::Error<Self::Error>> {
        reencode::utils::parse_global_section(self, globals, section)?;
        for _ in 0..self.plan.counters {
            globals.global(GlobalType { val_type: ValType::I64, mutable: true, shared: false }, &wasm_encoder::ConstExpr::i64_const(0));
        }
        Ok(())
    }

    fn parse_export_section(&mut self, exports: &mut ExportSection, section: wasmparser::ExportSectionReader<'_>) -> Result<(), reencode::Error<Self::Error>> {
        reencode::utils::parse_export_section(self, exports, section)?;
        for c in 0..self.plan.counters {
            exports.export(&format!("pc{c}"), ExportKind::Global, self.base + c);
        }
        Ok(())
    }

    fn parse_function_body(&mut self, code: &mut wasm_encoder::CodeSection, func: wasmparser::FunctionBody<'_>) -> Result<(), reencode::Error<Self::Error>> {
        let mut f: Function = self.new_function_with_parsed_locals(&func)?;
        let mut reader = func.get_operators_reader()?;
        let starts = &self.plan.starts[self.func];
        let mut idx = 0usize;
        while !reader.eof() {
            if let Some(c) = starts.get(&idx).and_then(|s| self.plan.segments[*s].counter) {
                let g = self.base + c;
                f.instruction(&Instruction::GlobalGet(g));
                f.instruction(&Instruction::I64Const(1));
                f.instruction(&Instruction::I64Add);
                f.instruction(&Instruction::GlobalSet(g));
            }
            f.instruction(&self.parse_instruction(&mut reader)?);
            idx += 1;
        }
        self.func += 1;
        code.function(&f);
        Ok(())
    }
}

/// Rewrite `wasm` so that segment `c` bumps the exported mutable global `pc{c}` each time it runs.
/// The module must have a global section (compiler output always has one).
pub fn instrument(wasm: &[u8], plan: &Plan) -> Result<Vec<u8>, String> {
    let mut globals = 0u32;
    let mut has_global_section = false;
    for payload in Parser::new(0).parse_all(wasm) {
        match payload.map_err(|e| e.to_string())? {
            Payload::GlobalSection(r) => {
                has_global_section = true;
                globals += r.count();
            }
            Payload::ImportSection(r) => {
                for imp in r.into_imports() {
                    if matches!(imp.map_err(|e| e.to_string())?.ty, wasmparser::TypeRef::Global(_)) {
                        globals += 1;
                    }
                }
            }
            _ => {}
        }
    }
    if !has_global_section {
        return Err("profile: the module has no global section".into());
    }
    let mut rw = Rewriter { plan, base: globals, func: 0 };
    let mut module = wasm_encoder::Module::new();
    reencode::utils::parse_core_module(&mut rw, &mut module, Parser::new(0), wasm).map_err(|e| format!("profile: {e}"))?;
    Ok(module.finish())
}

/// What one execution did, from the segment counts.
#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    /// Executed D-48 units per class (`locals_entry` included), without the dynamic bulk-length part.
    pub class_units: [u64; NC],
    /// Region entries per kind (`REGIONS`).
    pub entries: [u64; 4],
    /// Sum of operator costs wasmi charged for operators that were executed.
    pub wasmi_exec_ops: u64,
    /// Sum of operator costs wasmi charged up front for operators that were not executed (the tail).
    pub wasmi_tail: u64,
    /// wasmi fuel the rule predicts (without bulk length and translation charges).
    pub replay_wasmi: u64,
    /// The same rule with the D-48 prices (what wasmi would count with `Config::operator_cost` = D-48 table).
    pub replay_d48_regions: u64,
}

impl Summary {
    /// D-48 units of the static part (everything the meter charges except bulk length).
    pub fn d48_static(&self) -> u64 {
        self.class_units.iter().sum()
    }
}

/// `counts[c]` is the value of counter `c`.
pub fn summarize(plan: &Plan, counts: &[u64]) -> Summary {
    let mut s = Summary { class_units: [0; NC], entries: [0; 4], wasmi_exec_ops: 0, wasmi_tail: 0, replay_wasmi: 0, replay_d48_regions: 0 };
    for seg in &plan.segments {
        let n = seg.counter.map_or(0, |c| counts[c as usize]);
        for (k, u) in seg.class_units.iter().enumerate() {
            s.class_units[k] += n * u;
        }
        s.wasmi_exec_ops += n * seg.wasmi_ops;
    }
    let mut charged_ops = 0u64;
    for r in &plan.regions {
        let n = plan.segments[r.entry_segment].counter.map_or(0, |c| counts[c as usize]);
        s.entries[r.kind] += n;
        charged_ops += n * r.wasmi_ops;
        s.replay_wasmi += n * (1 + r.wasmi_ops + r.locals);
        s.replay_d48_regions += n * (1 + r.d48_ops + r.locals);
    }
    s.wasmi_tail = charged_ops - s.wasmi_exec_ops;
    s
}

/// Instrument `wasm`, run `run(n)` on a bare wasmi (no fuel, no host), return `(result, summary)`.
pub fn profile_run(wasm: &[u8], plan: &Plan, n: i32) -> Result<(u32, Summary), String> {
    let inst_wasm = instrument(wasm, plan)?;
    let mut cfg = wasmi::Config::default();
    cfg.wasm_bulk_memory(true).wasm_multi_value(true).wasm_sign_extension(true).wasm_mutable_global(true);
    let engine = wasmi::Engine::new(&cfg);
    let module = wasmi::Module::new(&engine, &inst_wasm[..]).map_err(|e| format!("profile: module: {e}"))?;
    let mut store = wasmi::Store::new(&engine, ());
    let inst = wasmi::Linker::<()>::new(&engine).instantiate_and_start(&mut store, &module).map_err(|e| format!("profile: instantiate: {e}"))?;
    if let Ok(init) = inst.get_typed_func::<(), ()>(&store, "oxi_init") {
        init.call(&mut store, ()).map_err(|e| format!("profile: oxi_init: {e}"))?;
    }
    // Counters are read after `run`; `oxi_init`'s own executions are included in the counts, so zero them first.
    let mut counts = vec![0u64; plan.counters as usize];
    let mut before = vec![0u64; plan.counters as usize];
    for (c, b) in before.iter_mut().enumerate() {
        *b = read_counter(inst, &store, c)?;
    }
    let f = inst.get_typed_func::<i32, i32>(&store, "run").map_err(|e| format!("profile: run export: {e}"))?;
    let r = f.call(&mut store, n).map_err(|e| format!("profile: run: {e}"))?;
    for (c, v) in counts.iter_mut().enumerate() {
        *v = read_counter(inst, &store, c)? - before[c];
    }
    Ok((r as u32, summarize(plan, &counts)))
}

fn read_counter(inst: wasmi::Instance, store: &wasmi::Store<()>, c: usize) -> Result<u64, String> {
    match inst.get_global(store, &format!("pc{c}")).map(|g| g.get(store)) {
        Some(wasmi::Val::I64(v)) => Ok(v as u64),
        other => Err(format!("profile: counter pc{c}: {other:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasm_encoder::{BlockType, CodeSection, ConstExpr, ExportSection, FunctionSection, GlobalSection, Module, TypeSection};

    /// A module with a global section and one exported `run(i32) -> i32` whose body is `body`.
    fn module(locals: Vec<(u32, ValType)>, body: &[Instruction<'_>]) -> Vec<u8> {
        let mut m = Module::new();
        let mut t = TypeSection::new();
        t.ty().function([ValType::I32], [ValType::I32]);
        m.section(&t);
        let mut f = FunctionSection::new();
        f.function(0);
        m.section(&f);
        let mut g = GlobalSection::new();
        g.global(GlobalType { val_type: ValType::I32, mutable: true, shared: false }, &ConstExpr::i32_const(0));
        m.section(&g);
        let mut e = ExportSection::new();
        e.export("run", ExportKind::Func, 0);
        m.section(&e);
        let mut c = CodeSection::new();
        let mut func = Function::new(locals);
        for i in body {
            func.instruction(i);
        }
        func.instruction(&Instruction::End);
        c.function(&func);
        m.section(&c);
        m.finish()
    }

    /// wasmi's own fuel for `run(n)` with the default operator table (bare engine, same features as the harness).
    fn real_fuel(wasm: &[u8], n: i32) -> u64 {
        let mut cfg = wasmi::Config::default();
        cfg.consume_fuel(true).wasm_bulk_memory(true).wasm_multi_value(true).wasm_sign_extension(true).wasm_mutable_global(true).compilation_mode(wasmi::CompilationMode::Eager);
        let engine = wasmi::Engine::new(&cfg);
        let module = wasmi::Module::new(&engine, wasm).unwrap();
        let mut store = wasmi::Store::new(&engine, ());
        let inst = wasmi::Linker::<()>::new(&engine).instantiate_and_start(&mut store, &module).unwrap();
        store.set_fuel(u64::MAX / 4).unwrap();
        let start = store.get_fuel().unwrap();
        inst.get_typed_func::<i32, i32>(&store, "run").unwrap().call(&mut store, n).unwrap();
        start - store.get_fuel().unwrap()
    }

    fn check(wasm: &[u8], n: i32) -> Summary {
        let p = plan(wasm).unwrap();
        let (_, s) = profile_run(wasm, &p, n).unwrap();
        assert_eq!(s.replay_wasmi, real_fuel(wasm, n), "replay of the wasmi charging rule must equal the measured fuel (n = {n}): {s:?}");
        s
    }

    #[test]
    fn straight_line_code_costs_one_per_operator_plus_the_function_site() {
        use Instruction::*;
        let w = module(vec![], &[LocalGet(0), I32Const(3), I32Add, Drop, LocalGet(0)]);
        let s = check(&w, 5);
        assert_eq!(s.replay_wasmi, 1 + 4); // site + (get, const, add, get); drop is free
        assert_eq!(s.entries, [1, 0, 0, 0]);
        assert_eq!(s.wasmi_tail, 0);
    }

    #[test]
    fn a_loop_pays_its_whole_region_on_every_iteration_even_when_it_exits_early() {
        use Instruction::*;
        // i = n; loop { if (i == 0) return 7; i -= 1; <tail: 5 operators never reached on the last pass>; br_if i != 0 ... }
        let body = [
            Loop(BlockType::Empty),
            LocalGet(0),
            I32Eqz,
            If(BlockType::Empty),
            I32Const(7),
            Return,
            End,
            LocalGet(0),
            I32Const(1),
            I32Sub,
            LocalSet(0),
            Br(0),
            End,
            I32Const(0),
        ];
        let w = module(vec![], &body);
        for n in [0, 1, 5, 40] {
            let s = check(&w, n);
            assert_eq!(s.entries[1], u64::from(n as u32) + 1, "one loop entry per iteration");
        }
    }

    #[test]
    fn code_after_a_loop_is_charged_to_the_function_region_at_entry() {
        use Instruction::*;
        // the function returns from inside the loop, so the 3 operators after the loop never run but are still paid
        let body = [Loop(BlockType::Empty), I32Const(1), Return, End, I32Const(1), I32Const(2), I32Add];
        let w = module(vec![], &body);
        let s = check(&w, 0);
        assert!(s.wasmi_tail >= 3, "{s:?}");
    }

    #[test]
    fn if_else_regions_are_entered_separately_and_blocks_inherit() {
        use Instruction::*;
        let body = [
            Block(BlockType::Empty),
            LocalGet(0),
            If(BlockType::Result(ValType::I32)),
            I32Const(10),
            Else,
            I32Const(20),
            I32Const(1),
            I32Add,
            End,
            Drop,
            End,
            I32Const(0),
        ];
        let w = module(vec![], &body);
        let s0 = check(&w, 0);
        let s1 = check(&w, 1);
        assert_eq!((s0.entries, s1.entries), ([1, 0, 0, 1], [1, 0, 1, 0]));
    }

    #[test]
    fn locals_zeroing_goes_into_the_function_site() {
        use Instruction::*;
        let w = module(vec![(17, ValType::I32)], &[LocalGet(0)]);
        let s = check(&w, 1);
        assert_eq!(s.class_units[LOCALS_ENTRY], 3);
        assert_eq!(s.replay_wasmi, 1 + 1 + 3);
    }

    #[test]
    fn dead_code_after_a_branch_is_still_charged_to_the_region() {
        use Instruction::*;
        let body = [Block(BlockType::Empty), Br(0), Loop(BlockType::Empty), I32Const(1), Drop, End, I32Const(2), Drop, End, I32Const(0)];
        let w = module(vec![], &body);
        check(&w, 0);
    }

    #[test]
    fn the_classes_cover_the_cost_table() {
        assert_eq!(classify(&Operator::I32Add), 0);
        assert_eq!(classify(&Operator::F64Add), 1);
        assert_eq!(classify(&Operator::I32DivS), 2);
        assert_eq!(classify(&Operator::F64Sqrt), 3);
        assert_eq!(classify(&Operator::Call { function_index: 0 }), 11);
        assert_eq!(classify(&Operator::MemoryCopy { dst_mem: 0, src_mem: 0 }), 15);
    }
}
