//! The driver: entry points, the instantiation worklist, function/constructor/initialiser
//! lowering, the `main` wrapper and the `.oxs` -> Wasm pipeline.

use crate::ctx::{DefAst, GKey, Job, Lw};
use crate::fb::Fb;
use crate::fx::{CtorState, Fx, FnKind, Slot, THIS_FIELD};
use crate::{Diagnostic, Diagnostics};
use oxiscript_abi::idl::Interface;
use oxiscript_abi::manifest::Need;
use oxiscript_check::{CheckOptions, Checked, DefId, DefKind, ModuleLoader, NoLoader, ParamId, Ty, TyKind};
use oxiscript_ir::{self as ir, FieldRef, Op, Terminator, Ty as It, TypeRef, ValueId};
use oxiscript_syntax::visit::Visitor;
use oxiscript_syntax::{FileId, ItemKind, MemberKind, Module, PatternKind, Span};
use std::collections::HashMap;

/// The IR type of the capability handle a `needs` line stands for: `cap` of its import module.
fn need_cap_ty(n: &Need) -> It {
    It::Cap(format!("{}@{}", n.module, n.version))
}

/// Options of the pipeline.
#[derive(Clone, Debug)]
pub struct Options {
    pub runtime: oxiscript_wasm::RuntimeMode,
    /// Validate the generated Wasm.
    pub validate_output: bool,
    /// Lower every non-generic function, method and constructor, not only what `main` and the
    /// exports reach (tests and tools that want all code verified).
    pub lower_all: bool,
    /// Compilation target (docs/oxiscript/abi.md 3.6); recorded in the manifest.
    pub target: oxiscript_wasm::Target,
    /// Maximum number of generic instantiations before `OXS-E0701` (default [`crate::MAX_INSTANCES`]).
    pub max_instantiations: usize,
    /// When `runtime == RuntimeMode::Linked`, link the debug build of `oxiscript-rc`
    /// (requires the `debug-runtime` feature of `oxiscript-wasm`).
    pub debug_runtime: bool,
    /// OxiIR optimisation level (stage 8.Perf): 0 = exactly what the lowering emitted
    /// (the reference for the differential harness), 1 = retain/release elision
    /// (`oxiscript_ir::opt`). `Options::default()` reads the environment variable `OXI_OPT`
    /// (`0` or `1`) when set, so a whole test suite can run at either level.
    pub opt_level: u8,
    /// The opt-in for linked Rust crates (8.N slice 2). Default: none allowed (`OXS-E0412` at the first `rust:`
    /// import). `oxi` fills it from `oxi.toml`; `oxiterm-core` from the page's own attribute and the operator.
    pub rust: oxiscript_check::RustPolicy,
    /// When set, inline `rust function` declarations are refused in `oxiscript-check` (`OXS-E0413`) with
    /// this explanation (used by browser playground / course builds where `rustc` is unavailable).
    pub inline_rust_unavailable_reason: Option<String>,
    /// Compiled custom 8.N user Rust runtime (`oxiscript-rc` + `oxiscript-rtbridge` + opted-in local/inline
    /// Rust crates) produced by the trusted toolchain (`oxiscript-cli`), passed through to `oxiscript-wasm`.
    pub custom_runtime: Option<oxiscript_wasm::CustomRuntime>,
    /// Resource request from the project manifest (`oxi.toml` `[limits]`, stage 8.Lim). A program
    /// that also carries `@limits` on `main` is refused (`OXS-E0431`): one place per program.
    pub limits: Option<oxiscript_abi::limits::LimitsRequest>,
    /// Instrument the compiled Wasm module with in-module D-48 fuel and depth accounting (`oxi_budget`,
    /// `oxi_depth`, `oxi_unlimited`). Default `false` (`wasmi` interpreter hosts — `oxi run`,
    /// `oxi test`, playground, OxiUI page scripts, and embedders — count fuel directly in `wasmi`
    /// without in-module metering overhead); `oxi-native --fuel-mode on` / `BuildOptions::hosting()`
    /// and D-48 parity tests set `true`.
    pub instrument_fuel: bool,
    /// Share Wasm locals between values with disjoint live ranges (`oxiscript_wasm::CompileOptions::reuse_locals`,
    /// default `true`); `false` is the reference of the 8.IR2 differential harness.
    pub reuse_locals: bool,
    /// The code generation pipeline (`oxiscript_wasm::CompileOptions::pipeline`, default v2); v1 is the reference of the
    /// 8.IR2 differential harness.
    pub pipeline: oxiscript_wasm::Pipeline,
    /// Fact producers of stage 8.IR2 S5 (`oxiscript_ir::facts`), run after the reference-count optimiser at
    /// `opt_level >= 1`; `None` = none (the reference of the differential harness). The default is
    /// [`FactOptions::PRODUCTION`](ir::facts::FactOptions::PRODUCTION), or what the environment variable `OXI_FACTS`
    /// says: `0` = none, `nonnull` = the facts of slice S5 only, `check` = [`FactOptions::CHECK`](ir::facts::FactOptions::CHECK) (every fact kind, each
    /// followed by a run-time `assert.fact`, module attribute `#check_facts`).
    pub facts: Option<ir::facts::FactOptions>,
    /// Names from `oxi.toml` `[isolates]` (exported functions of the entry module that are isolate entries).
    pub isolates: Vec<String>,
    /// The switches of the 8.IR2 differential harness (the async split, L-1); the defaults are production.
    pub flags: LowerFlags,
    /// Record the IR origins of the emitted code in `CompileOutput::ir_origins` (8.IR2 S6; off by default, one more pass).
    pub record_origins: bool,
    /// The small-function inliner (stage 8.Perf.2e, `opt_level >= 1`); the default is
    /// [`InlineOptions::DEFAULT`](ir::inline::InlineOptions::DEFAULT), or what the environment variable `OXI_INLINE` says
    /// (`0` = off, `N` = callees of up to `N` instructions).
    pub inline: ir::inline::InlineOptions,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            runtime: oxiscript_wasm::RuntimeMode::Linked,
            validate_output: true,
            lower_all: false,
            target: oxiscript_wasm::Target::Device,
            max_instantiations: crate::MAX_INSTANCES,
            debug_runtime: false,
            opt_level: default_opt_level(),
            rust: oxiscript_check::RustPolicy::default(),
            inline_rust_unavailable_reason: None,
            custom_runtime: None,
            limits: None,
            instrument_fuel: false,
            reuse_locals: true,
            pipeline: oxiscript_wasm::Pipeline::V2,
            facts: default_facts(),
            isolates: Vec::new(),
            flags: LowerFlags::default(),
            record_origins: false,
            inline: ir::inline::InlineOptions::from_env(),
        }
    }
}

/// Where the async state-machine transform runs (stage 8.IR2 S6, spec 5.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AsyncSplit {
    /// The lowering emits the `await` terminator and `oxiscript_ir::async_split::split_async` runs where `finish_async`
    /// ran (the default).
    Ir,
    /// The in-lowering split of the A3 lowering with its `@__park` marker: the reference of the S6 port differential,
    /// kept until the v1 path is deleted.
    Lowering,
    /// Stop before the split and return the pre-split module, marked `#form(presplit)` (tests of rules A-1..A-4 and,
    /// later, bug shapes).
    Presplit,
}

/// Switches of the lowering that exist for the differential harness of stage 8.IR2 (spec 10.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LowerFlags {
    pub async_split: AsyncSplit,
    /// Lowering change L-1 (spec 11): a recursive copy-on-write field write retains its borrowed parent for the
    /// duration of the write. `false` is the pre-S6 lowering (the reference of the L-1 fuel count, Q-IR2-8).
    pub l1: bool,
}

impl Default for LowerFlags {
    /// `OXI_ASYNC_SPLIT=lowering|presplit` and `OXI_L1=0` select the other arms.
    fn default() -> Self {
        let async_split = match std::env::var("OXI_ASYNC_SPLIT").as_deref() {
            Ok("lowering") => AsyncSplit::Lowering,
            Ok("presplit") => AsyncSplit::Presplit,
            _ => AsyncSplit::Ir,
        };
        LowerFlags { async_split, l1: std::env::var("OXI_L1").as_deref() != Ok("0") }
    }
}

/// The verification level of the compiler's own output (stage 8.IR2 S6, spec 11): the Ownership verifier with the extended
/// checks as errors is mandatory in debug builds, in every test and gate run, and wherever `OXI_OWNERSHIP` is set to
/// anything but `0` (the same switch as the optimiser's recheck, `opt.rs`); a release compile skips it unless asked,
/// because it costs compile time (PG-8, `docs/stages/8.IR2/implementation-s6.md`). `OXI_OWNERSHIP=0` turns it off in a debug
/// build too (used to measure release behaviour).
pub fn ownership_level() -> ir::VerifyLevel {
    let on = match std::env::var("OXI_OWNERSHIP").as_deref() {
        Ok("0") => false,
        Ok(_) => true,
        Err(_) => cfg!(debug_assertions),
    };
    if on { ir::VerifyLevel::OwnershipStrict } else { ir::VerifyLevel::Core }
}

/// The result of the whole pipeline.
pub struct CompileOutput {
    pub wasm: Vec<u8>,
    pub module: ir::Module,
    pub needs: Vec<Need>,
    /// Warnings of the lowering (none today).
    pub notes: Vec<Diagnostic>,
    /// Number of generic instantiations created during lowering.
    pub instantiations: usize,
    /// Static retain/release numbers of the optimiser (all zero effect at `opt_level` 0).
    pub opt_stats: ir::opt::OptStats,
    /// IR origins of the bytes of every program function of `wasm` before metering (`oxiscript_wasm::origin`, for 8.Direct).
    pub ir_origins: Vec<oxiscript_wasm::origin::FuncOrigins>,
}

/// The default of [`Options::facts`] (see there).
pub fn default_facts() -> Option<ir::facts::FactOptions> {
    match std::env::var("OXI_FACTS").as_deref() {
        Ok("0") => None,
        Ok("check") => Some(ir::facts::FactOptions::CHECK),
        Ok("nonnull") => Some(ir::facts::FactOptions::NONNULL_ONLY),
        _ => Some(ir::facts::FactOptions::PRODUCTION),
    }
}

/// Default optimisation level (see [`Options::opt_level`]).
pub const DEFAULT_OPT_LEVEL: u8 = 1;

/// [`DEFAULT_OPT_LEVEL`], or the value of the environment variable `OXI_OPT` when set.
pub fn default_opt_level() -> u8 {
    std::env::var("OXI_OPT").ok().and_then(|v| v.parse::<u8>().ok()).unwrap_or(DEFAULT_OPT_LEVEL)
}

/// A lowered program: the module and the capabilities (`needs`, in `oxi_init` order) it uses.
pub struct Lowered {
    pub module: ir::Module,
    pub needs: Vec<Need>,
    /// Warnings (none today; unfit exports are `OXS-E0121` errors in the checker).
    pub notes: Vec<Diagnostic>,
    /// Number of generic instantiations created during lowering.
    pub instantiations: usize,
    /// Where each generated function came from: IR function name -> its source function ([`FnOrigin`]).
    pub origins: HashMap<String, FnOrigin>,
}

/// The source function an IR function belongs to (for diagnostics about the generated code, such as `OXS-E0434`).
#[derive(Clone, Debug)]
pub struct FnOrigin {
    /// Name of the user's function, method or constructor.
    pub name: String,
    /// Span of its declaration.
    pub span: Span,
    /// `None` when the IR function is the user's function itself, else what the generated function is
    /// (`"the async state machine"`, `"a closure"`, ...).
    pub generated: Option<&'static str>,
}

pub(crate) fn check_diags(ck: &Checked) -> Diagnostics {
    Diagnostics(
        ck.errors()
            .map(|d| Diagnostic::new(d.code, d.message.clone(), Some(d.span)))
            .collect(),
    )
}

/// Lower a checked program to OxiIR. The result is verified by the caller (`compile_*` do).
pub fn lower(ck: &mut Checked, interfaces: &[Interface]) -> Result<ir::Module, Diagnostics> {
    lower_full(ck, interfaces).map(|l| l.module)
}

/// Like [`lower`], also returning the manifest `needs`.
pub fn lower_full(ck: &mut Checked, interfaces: &[Interface]) -> Result<Lowered, Diagnostics> {
    lower_with(ck, interfaces, false)
}

/// [`lower_full`] with the choice of lowering all code (`all`) or only the reachable part.
pub fn lower_with(ck: &mut Checked, interfaces: &[Interface], all: bool) -> Result<Lowered, Diagnostics> {
    lower_with_budget(ck, interfaces, all, crate::MAX_INSTANCES)
}

/// [`lower_with`] with an explicit generic-instantiation budget (`OXS-E0701` when exceeded).
pub fn lower_with_budget(
    ck: &mut Checked,
    interfaces: &[Interface],
    all: bool,
    max_instantiations: usize,
) -> Result<Lowered, Diagnostics> {
    lower_with_flags(ck, interfaces, all, max_instantiations, LowerFlags::default())
}

/// [`lower_with_budget`] with explicit [`LowerFlags`].
pub fn lower_with_flags(
    ck: &mut Checked,
    interfaces: &[Interface],
    all: bool,
    max_instantiations: usize,
    flags: LowerFlags,
) -> Result<Lowered, Diagnostics> {
    if !ck.ok() {
        return Err(check_diags(ck));
    }
    let srcs = ck.sources.clone();
    let asts: Vec<Module> = srcs
        .iter()
        .enumerate()
        .map(|(i, s)| oxiscript_syntax::parse(s, FileId(i as u32)).module)
        .collect();
    let mut lw = Lw::new(ck, &asts, interfaces.to_vec(), "program");
    lw.lower_all = all;
    lw.max_instances = max_instantiations;
    lw.flags = flags;
    lw.run()
}

impl<'c, 'a> Lw<'c, 'a> {
    /// The state-machine transform as an IR pass (`oxiscript_ir::async_split`), at the point where `finish_async` runs
    /// in the reference arm; afterwards the lowering's own tables learn what the pass created (strings, imports and
    /// helper functions are deduplicated by name there).
    fn split_with_ir(&mut self) {
        let bodies = std::mem::take(&mut self.async_bodies);
        let mut env = ir::async_split::SplitEnv { interned: self.data.len(), empty_str: self.data.get("").cloned() };
        if let Err(e) = ir::async_split::split_async(&mut self.out, &mut env) {
            let span = bodies.iter().find(|b| b.poll == e.func).and_then(|b| b.span);
            self.err("OXS-E0700", e.to_string(), span);
            return;
        }
        if let Some(n) = env.empty_str {
            self.data.entry(String::new()).or_insert(n);
        }
        for i in &self.out.imports {
            self.imports.entry((i.module.clone(), i.field.clone())).or_insert_with(|| i.name.clone());
        }
        for n in [ir::async_rt::CANCEL_CHILDREN_FUNC, ir::async_rt::RUN_DEFERS_FUNC] {
            if self.out.func(n).is_some() {
                self.helper_done.insert(n.to_string());
            }
        }
    }

    /// Drain the queued function/method/constructor lowering worklist.
    pub(crate) fn drain_jobs(&mut self) {
        while let Some(job) = self.jobs.pop_front() {
            if self.diags.len() >= 100 || self.budget_hit {
                break;
            }
            match job {
                Job::Fn { def, targs, sym } => {
                    if let Some(f) = self.lower_fn_job(def, targs, &sym) {
                        self.out.funcs.push(f);
                    }
                }
            }
        }
    }

    fn run(&mut self) -> Result<Lowered, Diagnostics> {
        // module initialisers first: they queue the functions they call
        let init = self.lower_init();
        self.out.funcs.push(init);
        // exported functions and `main`
        let entry = self.ck.entry;
        let exports: Vec<DefId> = self.ck.modules[0]
            .items
            .iter()
            .copied()
            .filter(|d| {
                let i = &self.ck.defs[d.0 as usize];
                i.kind == DefKind::Fn && i.exported && !i.local && i.tparams.is_empty() && Some(*d) != entry && self.ck.is_host_fn(*d)
            })
            .collect();
        for d in exports {
            self.fn_sym(d, Vec::new());
        }
        let user_main = entry.map(|d| self.fn_sym(d, Vec::new()));
        // isolate entries (`@isolate_entry`, `oxi.toml` `[isolates]`): source order is the entry number
        let entry_defs: Vec<DefId> = self.ck.modules[0]
            .items
            .iter()
            .copied()
            .filter(|d| {
                let i = &self.ck.defs[d.0 as usize];
                i.kind == DefKind::Fn && i.exported && !i.local && i.tparams.is_empty() && Some(*d) != entry && self.ck.is_isolate_entry(*d)
            })
            .collect();
        let isolate_entries: Vec<(DefId, String)> = entry_defs.into_iter().map(|d| (d, self.fn_sym(d, Vec::new()))).collect();
        if self.lower_all {
            self.queue_all_roots();
        }
        // statics and classes without explicit constructors are lowered on demand; run the worklist
        self.drain_jobs();
        if self.diags.is_empty() {
            match self.flags.async_split {
                AsyncSplit::Lowering => self.finish_async(),
                AsyncSplit::Ir => self.split_with_ir(),
                AsyncSplit::Presplit => self.out.attrs.push(ir::Attr { name: ir::async_split::PRESPLIT_FORM_ATTR.into(), args: vec!["presplit".into()] }),
            }
        }
        if !self.diags.is_empty() {
            return Err(Diagnostics(std::mem::take(&mut self.diags)));
        }
        let needs = self.compute_needs();
        let main = self.build_main(&needs, user_main);
        self.out.funcs.push(main);
        if !isolate_entries.is_empty() {
            self.build_isolate_entries(&needs, &isolate_entries);
        }
        let module = std::mem::take(&mut self.out);
        let notes = std::mem::take(&mut self.notes);
        let instantiations = self.instances;
        let origins = self.fn_origins(&module);
        Ok(Lowered {
            module,
            needs,
            notes,
            instantiations,
            origins,
        })
    }

    /// Map every IR function of `module` back to the source function it was made from (`generated` says how it differs).
    fn fn_origins(&self, module: &ir::Module) -> HashMap<String, FnOrigin> {
        let by_sym: HashMap<&str, DefId> = self.fn_syms.iter().map(|((d, _), s)| (s.as_str(), *d)).collect();
        let entry = self.ck.entry.and_then(|d| self.fn_syms.get(&(d, Vec::new())).map(|s| (d, s.as_str())));
        let mut out = HashMap::new();
        for f in &module.funcs {
            // generated functions name the function they were made in; follow the chain (a closure in a closure)
            let (mut cur, mut generated) = (f.name.as_str(), None);
            let mut hops = 0;
            let def = loop {
                if let Some(d) = by_sym.get(cur) {
                    break Some(*d);
                }
                if let Some((parent, what)) = self.sym_origin.get(cur) {
                    generated.get_or_insert(*what);
                    cur = parent.as_str();
                } else if let Some(base) = cur.strip_suffix("__poll").or_else(|| cur.strip_suffix("__cancel")) {
                    generated.get_or_insert("the async state machine");
                    cur = base;
                } else if cur == "main" {
                    generated.get_or_insert("the generated entry point");
                    break entry.map(|e| e.0);
                } else {
                    break None;
                }
                hops += 1;
                if hops > 64 {
                    break None;
                }
            };
            if let Some(d) = def {
                let info = &self.ck.defs[d.0 as usize];
                out.insert(f.name.clone(), FnOrigin { name: info.name.clone(), span: info.span, generated });
            }
        }
        out
    }

    /// Queue every non-generic function, method and constructor of every module.
    fn queue_all_roots(&mut self) {
        let n = self.ck.defs.len();
        for i in 0..n {
            if self.diags.len() >= 100 || self.budget_hit {
                break;
            }
            let d = DefId(i as u32);
            let info = &self.ck.defs[i];
            if !info.tparams.is_empty() || info.local {
                continue;
            }
            if let Some(o) = info.owner {
                if !self.ck.defs[o.0 as usize].tparams.is_empty() || self.ck.defs[o.0 as usize].local {
                    continue;
                }
            }
            let prelude = self.ck.prelude == Some(info.module);
            if prelude {
                continue;
            }
            match info.kind {
                DefKind::Fn | DefKind::Method | DefKind::Ctor if self.defast.contains_key(&d) => {
                    self.fn_sym(d, Vec::new());
                }
                _ => {}
            }
        }
    }

    fn compute_needs(&mut self) -> Vec<Need> {
        let mut needs: Vec<Need> = Vec::new();
        if let Some(entry) = self.ck.entry {
            let sig = self.ck.fns[&entry].clone();
            for p in &sig.params {
                if let TyKind::Adt(d, _) = self.ck.tys.kind(p.ty).clone() {
                    if let Some(h) = self.ck.hosts.get(&d) {
                        let n = Need {
                            module: h.module.clone(),
                            version: h.version,
                            interface: self.ck.defs[d.0 as usize].name.clone(),
                        };
                        if !needs.contains(&n) {
                            needs.push(n);
                        }
                    }
                }
            }
        }
        for imp in &self.out.imports {
            if let Some(itf) = self.interfaces.iter().find(|i| i.import_module() == imp.module) {
                let n = Need {
                    module: itf.module.clone(),
                    version: itf.version,
                    interface: itf.name.clone(),
                };
                if !needs.contains(&n) {
                    needs.push(n);
                }
            }
        }
        needs
    }

    /// The IR `main(caps...)`: module initialisers, then the program's `main` with its capabilities.
    /// Isolate entries (stage 8.4, D-64). For every entry `f(caps..., arg: i32)` an exported wrapper named `f` takes
    /// one `i32` per `needs` line (the capability handles of the child instance, in `oxi_init` order) and the
    /// start argument, picks the handles the entry asks for, and calls it (an `async` entry as a root task, like
    /// `main`). `main.child` is the child's initialiser: the module's own initialisers without the user's `main`
    /// (a child must not run the program again); the module attribute `isolates` lists the entry names and makes
    /// the code generator export it as `oxi_init_child` and the toolchain write the `oxi.isolates` section.
    fn build_isolate_entries(&mut self, needs: &[Need], entries: &[(DefId, String)]) {
        let mut fb = Fb::new("main.child");
        for n in needs {
            fb.param("cap", need_cap_ty(n), false);
        }
        fb.emit0(Op::Call { callee: "init.globals".into(), args: vec![] });
        fb.term(Terminator::Ret(vec![]));
        self.out.funcs.push(fb.finish());
        let mut names = Vec::new();
        for (d, sym) in entries {
            let name = self.ck.defs[d.0 as usize].name.clone();
            let sig = self.ck.fns[d].clone();
            let mut fb = Fb::new(&format!("iso.entry.{name}"));
            let params: Vec<ValueId> = needs.iter().map(|n| fb.param("cap", need_cap_ty(n), false)).collect();
            let arg = fb.param("arg", It::I32, false);
            let mut args = Vec::new();
            for p in &sig.params {
                let mut cap = None;
                if let TyKind::Adt(h, _) = self.ck.tys.kind(p.ty).clone() {
                    if let Some(hs) = self.ck.hosts.get(&h) {
                        let n = Need { module: hs.module.clone(), version: hs.version, interface: self.ck.defs[h.0 as usize].name.clone() };
                        cap = Some(needs.iter().position(|x| *x == n).map(|i| params[i]));
                    }
                }
                match cap {
                    // a capability the module never calls is not in `needs`: the entry gets an invalid handle
                    Some(None) => {
                        let ty = self.repr(p.ty).unwrap_or(It::I32);
                        args.push(fb.emit1(Op::CapNone, ty));
                    }
                    Some(Some(v)) => args.push(v),
                    None => args.push(arg),
                }
            }
            fb.f.export = true;
            fb.attr("export_name", &[&name]);
            if sig.is_async {
                let ret = self.subst(sig.ret, &[]);
                let r = self.ck.async_result(ret);
                let pend = fb.emit1(Op::Call { callee: sym.clone(), args }, It::Ref(self.pend_type(r.unwrap_or(oxiscript_check::ty::VOID))));
                self.emit_root_start(&mut fb, pend, r.unwrap_or(oxiscript_check::ty::VOID));
                fb.term(Terminator::Ret(vec![]));
            } else if self.subst(sig.ret, &[]) == oxiscript_check::ty::I32 {
                fb.f.rets.push(It::I32);
                let v = fb.emit1(Op::Call { callee: sym.clone(), args }, It::I32);
                fb.term(Terminator::Ret(vec![v]));
            } else {
                fb.emit0(Op::Call { callee: sym.clone(), args });
                fb.term(Terminator::Ret(vec![]));
            }
            self.out.funcs.push(fb.finish());
            names.push(name);
        }
        self.out.attrs.push(oxiscript_ir::Attr { name: "isolates".to_string(), args: names });
    }

    fn build_main(&mut self, needs: &[Need], user_main: Option<String>) -> ir::Func {
        let mut fb = Fb::new("main");
        let params: Vec<ValueId> = needs.iter().map(|n| fb.param("cap", need_cap_ty(n), false)).collect();
        fb.emit0(Op::Call {
            callee: "init.globals".into(),
            args: vec![],
        });
        if let (Some(um), Some(entry)) = (user_main, self.ck.entry) {
            // the user's main receives the first capabilities, in its own parameter order
            let sig = self.ck.fns[&entry].clone();
            let mut args = Vec::new();
            for p in &sig.params {
                if let TyKind::Adt(d, _) = self.ck.tys.kind(p.ty).clone() {
                    if let Some(h) = self.ck.hosts.get(&d) {
                        let n = Need {
                            module: h.module.clone(),
                            version: h.version,
                            interface: self.ck.defs[d.0 as usize].name.clone(),
                        };
                        if let Some(i) = needs.iter().position(|x| *x == n) {
                            args.push(params[i]);
                        }
                    }
                }
            }
            if sig.is_async {
                // an `async` main is the root task of the instance (AS-5)
                let ret = self.subst(sig.ret, &[]);
                let r = self.ck.async_result(ret);
                let pend = fb.emit1(Op::Call { callee: um, args }, It::Ref(self.pend_type(r.unwrap_or(oxiscript_check::ty::VOID))));
                self.emit_root_start(&mut fb, pend, r.unwrap_or(oxiscript_check::ty::VOID));
            } else {
                fb.emit0(Op::Call { callee: um, args });
            }
        }
        fb.term(Terminator::Ret(vec![]));
        fb.finish()
    }

    // ------------------------------------------------------------------ initialisers

    pub(crate) fn lower_init(&mut self) -> ir::Func {
        let order: Vec<u32> = self.ck.order.clone();
        let mut fx = Fx::new(self, "init.globals", 0, Vec::new());
        for m in order {
            let m = m as usize;
            if m >= fx.lw.asts.len() {
                continue;
            }
            let ast: &Module = &fx.lw.asts[m];
            for item in &ast.items {
                match &item.kind {
                    ItemKind::Var(v) => {
                        let PatternKind::Ident(id) = &v.pattern.kind else { continue };
                        let Some(init) = &v.init else { continue };
                        let Some(&d) = fx.lw.ck.modules[m].node_def.get(&item.id) else { continue };
                        let Some(g) = fx.lw.ck.globals.get(&d).cloned() else { continue };
                        let _ = id;
                        fx.with_ctx(m, Vec::new(), |fx| {
                            let o = fx.expr(init);
                            if let Some(v) = fx.own_of(o) {
                                fx.store_global(GKey::Global(d), g.ty, v);
                            }
                        });
                    }
                    ItemKind::Record(r) => {
                        let Some(&d) = fx.lw.ck.modules[m].node_def.get(&item.id) else { continue };
                        let rec = fx.lw.ck.records.get(&d).cloned();
                        let Some(rec) = rec else { continue };
                        // statics of generic classes are not supported (no instantiation context)
                        for mem in &r.members {
                            if let MemberKind::Field(f) = &mem.kind {
                                if f.is_static {
                                    let Some(init) = &f.init else { continue };
                                    let Some(idx) = rec.fields.iter().position(|x| x.is_static && x.name == f.name.name) else {
                                        continue;
                                    };
                                    let fty = rec.fields[idx].ty;
                                    fx.with_ctx(m, Vec::new(), |fx| {
                                        let o = fx.expr(init);
                                        if let Some(v) = fx.own_of(o) {
                                            fx.store_global(GKey::Static(d, idx as u32), fty, v);
                                        }
                                    });
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        fx.emit_return(None);
        fx.finish()
    }

    // ------------------------------------------------------------------ functions

    fn lower_fn_job(&mut self, def: DefId, targs: Vec<Ty>, sym: &str) -> Option<ir::Func> {
        match self.ck.defs[def.0 as usize].kind {
            DefKind::Fn | DefKind::Method => self.lower_plain(def, targs, sym),
            DefKind::Ctor => self.lower_ctor(def, targs, sym, true),
            DefKind::Class | DefKind::Struct => self.lower_ctor(def, targs, sym, false),
            _ => {
                self.unsupported("this definition", None);
                None
            }
        }
    }

    fn lower_plain(&mut self, def: DefId, targs: Vec<Ty>, sym: &str) -> Option<ir::Func> {
        let info = self.ck.defs[def.0 as usize].clone();
        let sig = self.ck.fns.get(&def)?.clone();
        let map: Vec<(ParamId, Ty)> = sig.tparams.iter().copied().zip(targs.iter().copied()).collect();
        let Some(DefAst::Fn(decl)) = self.defast.get(&def).copied() else {
            self.unsupported("a function without a body", Some(info.span));
            return None;
        };
        if !decl.mods.is_rust && decl.body.is_none() {
            self.unsupported("a function without a body", Some(info.span));
            return None;
        }
        let ret = self.subst(sig.ret, &map);
        let m = info.module as usize;
        let mut is_export = info.exported && m == 0 && info.kind == DefKind::Fn && !info.local && Some(def) != self.ck.entry && self.ck.is_host_fn(def);
        let name = info.name.clone();
        if is_export && !self.abi_exportable(&sig, &map) {
            // 8.T rejects such exports (`OXS-E0121`), so this cannot fire for a checked program.
            self.unsupported(&format!("the export `{name}`: its signature does not fit ABI 1.0 (the checker should have rejected it)"), Some(info.span));
            is_export = false;
        }
        if sig.is_async {
            return self.lower_async_fn(def, &info, &sig, decl, &map, &targs, sym, is_export);
        }
        let owner_args: Vec<Ty> = match info.owner {
            Some(o) => {
                let n = self.ck.defs[o.0 as usize].tparams.len();
                targs.iter().take(n).copied().collect()
            }
            None => Vec::new(),
        };
        let mut fx = Fx::new(self, sym, m, map.clone());
        fx.fn_def = Some(def);
        fx.ret_ty = ret;
        fx.kind = if sig.mutating { FnKind::Mutating } else { FnKind::Plain };
        if let Some(body) = decl.body.as_ref() {
            fx.scan_assigned_body(|sc| sc.visit_block(body));
            fx.collect_defer_cells(body);
        }
        // receiver
        if let (Some(owner), false) = (info.owner, sig.is_static) {
            let this_ty = {
                let t = fx.lw.ck.tys.adt(owner, &owner_args);
                t
            };
            if let (Some(irt), Some(&tl)) = (fx.lw.repr(this_ty), fx.lw.ck.modules[m].this_locals.get(&def)) {
                let own = sig.mutating;
                let v = fx.fb.param("this", irt.clone(), own);
                fx.this_key = Some(tl.0);
                fx.declare(tl.0, Slot::Ssa { v, owned: own });
                if own {
                    fx.fb.f.rets.push(irt);
                }
            }
        }
        for (i, p) in decl.params.iter().enumerate() {
            let pty = fx.lw.subst(sig.params[i].ty, &map);
            if decl.mods.is_rust {
                if let Some(irt) = fx.lw.repr(pty) {
                    fx.fb.param("p", irt, false);
                }
                continue;
            }
            let Some(&l) = fx.lw.ck.modules[m].binding_local.get(&p.name.id) else { continue };
            if let Some(irt) = fx.lw.repr(pty) {
                let v = fx.fb.param("p", irt, false);
                fx.bind_param(l, v);
            }
        }
        if let Some(r) = fx.lw.repr(ret) {
            fx.fb.f.rets.push(r);
        }
        if is_export {
            fx.fb.f.export = true;
            let wasm_name = fx.lw.ck.modules[m].attrs.get(&info.node).and_then(|v| v.iter().find(|(n, _)| n == "export_name")).and_then(|(_, a)| a.first().cloned()).unwrap_or_else(|| name.clone());
            fx.fb.attr("export_name", &[&wasm_name]);
        }
        if decl.mods.is_rust {
            fx.lower_inline_rust_fn(m, def, ret);
            return Some(fx.finish());
        }
        if let Some(iname) = fx.lw.ck.intrinsic_of(def).map(str::to_string) {
            let pvals: Vec<ValueId> = fx.fb.f.params.iter().map(|p| p.value).collect();
            let o = fx.emit_intrinsic(&iname, &pvals, ret, Some(info.span));
            let v = fx.own_of(o);
            fx.emit_return(v);
            return Some(fx.finish());
        }
        if let Some(body) = decl.body.as_ref() {
            fx.block_stmts(body);
        }
        Some(fx.finish())
    }

    /// ABI 1.0 export boundary: scalars, capability handles and `str`/`[u8]` parameters, scalar results.
    fn abi_exportable(&mut self, sig: &oxiscript_check::FnSig, map: &[(ParamId, Ty)]) -> bool {
        let ok_param = |t: &It| t.is_flat() || matches!(t, It::Str) || matches!(t, It::Array(e) if **e == It::U8);
        for p in &sig.params {
            let t = self.subst(p.ty, map);
            if let Some(r) = self.repr(t) {
                if !ok_param(&r) {
                    return false;
                }
            }
        }
        if sig.is_async {
            // `@host async`: the Wasm export is synchronous and returns nothing (the checker requires `void`)
            return true;
        }
        let rt = self.subst(sig.ret, map);
        match self.repr(rt) {
            Some(r) => r.is_flat(),
            None => true,
        }
    }

    fn lower_ctor(&mut self, def: DefId, targs: Vec<Ty>, sym: &str, explicit: bool) -> Option<ir::Func> {
        let info = self.ck.defs[def.0 as usize].clone();
        let (class, ctor_sig) = if explicit {
            (info.owner?, self.ck.fns.get(&def).cloned())
        } else {
            (def, None)
        };
        let m = self.ck.defs[class.0 as usize].module as usize;
        let cmap = self.tparam_map(class, &targs);
        let class_ty = self.ck.tys.adt(class, &targs);
        let ir_ty = self.struct_name(class, &targs);
        let map: Vec<(ParamId, Ty)> = match &ctor_sig {
            Some(s) => s.tparams.iter().copied().zip(targs.iter().copied()).collect(),
            None => cmap.clone(),
        };
        let mut fx = Fx::new(self, sym, m, map.clone());
        fx.fn_def = Some(def);
        fx.ret_ty = class_ty;
        fx.fb.f.rets = vec![It::Ref(ir_ty.clone())];
        fx.ctor = Some(CtorState {
            class,
            ir_ty,
            args: targs,
            materialised: None,
        });
        let decl = match fx.lw.defast.get(&def).copied() {
            Some(DefAst::Fn(d)) if explicit => Some(d),
            _ => None,
        };
        if let Some(d) = decl {
            if let Some(b) = &d.body {
                fx.scan_assigned_body(|sc| sc.visit_block(b));
                fx.collect_defer_cells(b);
            }
        }
        if let Some(&tl) = fx.lw.ck.modules[m].this_locals.get(&def) {
            fx.this_key = Some(tl.0);
        }
        if let (Some(d), Some(sig)) = (decl, &ctor_sig) {
            for (i, p) in d.params.iter().enumerate() {
                let pty = fx.lw.subst(sig.params[i].ty, &map);
                let Some(&l) = fx.lw.ck.modules[m].binding_local.get(&p.name.id) else { continue };
                if let Some(irt) = fx.lw.repr(pty) {
                    let v = fx.fb.param("p", irt, false);
                    fx.bind_param(l, v);
                }
            }
        }
        // field initialisers run first, in declaration order
        fx.init_ctor_fields(class, &cmap);
        fx.ctor_base_scopes = fx.scopes.len();
        if let Some(d) = decl {
            if let Some(b) = &d.body {
                fx.push_scope();
                fx.ctor_base_scopes = fx.scopes.len();
                for s in &b.stmts {
                    fx.stmt(s);
                }
                fx.pop_scope();
            }
        }
        fx.ctor_finish();
        Some(fx.finish())
    }
}

impl<'l, 'c, 'a> Fx<'l, 'c, 'a> {
    pub fn store_global(&mut self, key: GKey, ty: Ty, v: ValueId) {
        let ty = self.lw_ty(ty);
        let g = self.lw.global_ir(key, ty);
        let val = if g.wrapped {
            self.fb.emit1(Op::Opt { val: v }, It::Opt(Box::new(g.vty.clone())))
        } else {
            v
        };
        self.fb.emit0(Op::GlobalSet { name: g.sym.clone(), val });
    }

    fn lw_ty(&mut self, t: Ty) -> Ty {
        self.cty(t)
    }

    /// Evaluate the initialisers of the instance fields into virtual field variables.
    fn init_ctor_fields(&mut self, class: DefId, cmap: &[(ParamId, Ty)]) {
        let rec = self.lw.ck.records[&class].clone();
        let module = self.lw.ck.defs[class.0 as usize].module as usize;
        for (i, f) in rec.fields.iter().enumerate() {
            if f.is_static {
                continue;
            }
            let key = THIS_FIELD | i as u32;
            let fty = self.lw.subst(f.ty, cmap);
            let Some(irt) = self.lw.repr(fty) else { continue };
            if f.has_init {
                if let Some(init) = self.field_init_expr(class, &f.name) {
                    let o = self.with_ctx(module, cmap.to_vec(), |fx| fx.expr(init));
                    if let Some(v) = self.own_of(o) {
                        self.env.insert(key, Slot::Ssa { v, owned: true });
                        continue;
                    }
                }
            }
            // scalars and nullable references default to zero / null; other fields must be assigned
            let d = match &irt {
                It::Opt(_) => Some(self.fb.emit1(Op::Null, irt.clone())),
                t if t.is_flat() => Some(self.dummy(t)),
                It::Str => {
                    let v = self.str_const("");
                    self.retain(v);
                    Some(v)
                }
                It::Array(_) => Some(self.fb.emit1(Op::ArrayEmpty, irt.clone())),
                _ => None,
            };
            if let Some(v) = d {
                self.env.insert(key, Slot::Ssa { v, owned: true });
            }
        }
    }

    /// Allocate the object of the constructor under lowering from the virtual field variables.
    pub fn materialise_ctor_this(&mut self) -> Option<ValueId> {
        let (class, ir_ty, args, done) = {
            let c = self.ctor.as_ref()?;
            (c.class, c.ir_ty.clone(), c.args.clone(), c.materialised)
        };
        if done.is_some() {
            return done;
        }
        if self.scopes.len() > self.ctor_base_scopes.max(1) || !self.loops.is_empty() {
            self.lw.unsupported(
                "using `this` as a value inside nested control flow of a constructor before it is complete",
                None,
            );
        }
        let rec = self.lw.ck.records[&class].clone();
        let obj = self.fb.emit1(
            Op::Alloc(TypeRef {
                ty: ir_ty.clone(),
                variant: None,
            }),
            It::Ref(ir_ty.clone()),
        );
        let cmap = self.lw.tparam_map(class, &args);
        for (i, f) in rec.fields.iter().enumerate() {
            if f.is_static {
                continue;
            }
            let key = THIS_FIELD | i as u32;
            let fty = self.lw.subst(f.ty, &cmap);
            if self.lw.repr(fty).is_none() {
                continue;
            }
            if let Some(Slot::Ssa { v, .. }) = self.env.remove(&key) {
                self.fb.emit0(Op::SetField {
                    field: FieldRef {
                        ty: ir_ty.clone(),
                        variant: None,
                        field: f.name.clone(),
                    },
                    obj,
                    val: v,
                    init: true,
                });
            } else {
                self.lw.unsupported("a constructor path that leaves a field unassigned", None);
            }
        }
        if let Some(c) = self.ctor.as_mut() {
            c.materialised = Some(obj);
        }
        if let Some(k) = self.this_key {
            self.declare(k, Slot::Ssa { v: obj, owned: true });
        }
        Some(obj)
    }

    /// End of a constructor body (or a `return;` inside it): build the object and return it.
    pub fn ctor_finish(&mut self) {
        if self.dead {
            return;
        }
        let Some(obj) = self.materialise_ctor_this() else { return };
        // the returned object is not released with the scopes
        if let Some(k) = self.this_key {
            self.env.insert(k, Slot::Ssa { v: obj, owned: false });
        }
        self.emit_return(Some(obj));
    }

}

// ------------------------------------------------------------------------------ pipeline

pub(crate) fn convert_wasm(d: &oxiscript_wasm::Diagnostics) -> Diagnostics {
    Diagnostics(
        d.0.iter()
            .map(|x| Diagnostic::new(x.code, x.to_string(), None))
            .collect(),
    )
}

/// [`convert_wasm`] with the source position of the function a refusal names: the span of its declaration, and for
/// generated code (async state machine, closure) the user function it belongs to, said in the message.
fn convert_wasm_at(d: &oxiscript_wasm::Diagnostics, origins: &HashMap<String, FnOrigin>) -> Diagnostics {
    Diagnostics(
        d.0.iter()
            .map(|x| {
                let o = x.func.as_ref().and_then(|f| origins.get(f));
                // with a source position the message needs neither the code nor the internal symbol (`crowded.5`)
                let mut msg = match (o, &x.func) {
                    (Some(o), Some(f)) => x.message.replace(&format!("`{f}`"), &format!("`{}`", o.name)),
                    _ => x.to_string(),
                };
                if let (Some(o), Some(g)) = (o, o.and_then(|o| o.generated)) {
                    // "a closure in `f` needs a frame of N values ...", not "function `f` needs ... (this is a closure of `f`)"
                    msg = msg.replacen(&format!("function `{}`", o.name), &format!("{g} in `{}`", o.name), 1);
                }
                Diagnostic::new(x.code, msg, o.map(|o| o.span))
            })
            .collect(),
    )
}

/// Span of `@limits` on `export function main` (or `main`'s name span when budget comes from `oxi.toml`).
fn main_limits_span(src: &str) -> Option<oxiscript_syntax::Span> {
    let (m, _) = oxiscript_syntax::parse_module(src);
    for it in &m.items {
        if let ItemKind::Fn(f) = &it.kind {
            if f.name.name == "main" && it.export {
                if let Some(a) = it.attrs.iter().find(|a| !a.inner && a.name.name == "limits") {
                    return Some(a.span);
                }
                return Some(f.name.span);
            }
        }
    }
    None
}

/// Appends a custom section (id 0, name, payload) to a finished module. Custom sections may follow every other
/// section, so this never invalidates the module.
fn append_custom_section(wasm: &mut Vec<u8>, name: &str, payload: &[u8]) {
    fn leb(out: &mut Vec<u8>, mut v: usize) {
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
    let mut body = Vec::new();
    leb(&mut body, name.len());
    body.extend_from_slice(name.as_bytes());
    body.extend_from_slice(payload);
    wasm.push(0);
    leb(wasm, body.len());
    wasm.extend_from_slice(&body);
}

/// Check, lower, verify and compile a program with imports.
pub fn compile_program(
    entry_name: &str,
    src: &str,
    loader: &mut dyn ModuleLoader,
    interfaces: &[Interface],
    opts: &Options,
) -> Result<CompileOutput, Diagnostics> {
    let mut ck = oxiscript_check::check_program(
        entry_name,
        src,
        loader,
        &CheckOptions {
            hosts: interfaces.to_vec(),
            rust: opts.rust.clone(),
            inline_rust_unavailable_reason: opts.inline_rust_unavailable_reason.clone(),
            isolates: opts.isolates.clone(),
        },
    );
    compile_checked(&mut ck, src, interfaces, opts)
}

/// Lower, verify and compile a program that was already checked (`oxi check` and `oxi build` share this, so the
/// frame cap `OXS-E0434` and the other code-generation refusals are the same in both).
///
/// `src` is the entry module's source (for `@limits`). A program with front-end errors is refused with them.
pub fn compile_checked(ck: &mut Checked, src: &str, interfaces: &[Interface], opts: &Options) -> Result<CompileOutput, Diagnostics> {
    // `OXI_ASYNC_SPLIT=both` (8.IR2 S6, the port differential on every program of whatever suite runs): compile with
    // the in-lowering split and with `split_async` at the same commit and refuse to go on when the printed IR or the
    // Wasm differs
    if opts.flags.async_split == AsyncSplit::Ir && std::env::var("OXI_ASYNC_SPLIT").as_deref() == Ok("both") {
        let mut a = opts.clone();
        a.flags.async_split = AsyncSplit::Lowering;
        let ra = compile_checked_one(ck, src, interfaces, &a);
        let rb = compile_checked_one(ck, src, interfaces, opts);
        match (&ra, &rb) {
            (Ok(x), Ok(y)) => {
                let (tx, ty) = (ir::print_module(&x.module), ir::print_module(&y.module));
                if tx != ty {
                    let at = tx.lines().zip(ty.lines()).position(|(p, q)| p != q).unwrap_or(0);
                    panic!(
                        "async split port differential: printed IR differs at line {at}\n  lowering: {}\n  split_async: {}",
                        tx.lines().nth(at).unwrap_or("<end>"),
                        ty.lines().nth(at).unwrap_or("<end>")
                    );
                }
                assert!(x.wasm == y.wasm, "async split port differential: the Wasm differs ({} bytes against {})", x.wasm.len(), y.wasm.len());
                if let Some(log) = std::env::var_os("OXI_ASYNC_SPLIT_LOG") {
                    // one line per identical pair: `1` when the program has async bodies, else `0`
                    use std::io::Write as _;
                    let n_async = y.module.funcs.iter().filter(|f| f.has_attr(ir::async_rt::ASYNC_POLL_ATTR)).count();
                    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
                        let _ = writeln!(f, "{}", n_async);
                    }
                }
            }
            (Err(x), Err(y)) => assert!(x == y, "async split port differential: diagnostics differ\n{x}\n{y}"),
            _ => panic!("async split port differential: one arm compiles, the other does not"),
        }
        return rb;
    }
    compile_checked_one(ck, src, interfaces, opts)
}

fn compile_checked_one(ck: &mut Checked, src: &str, interfaces: &[Interface], opts: &Options) -> Result<CompileOutput, Diagnostics> {
    if !ck.ok() {
        return Err(check_diags(ck));
    }
    let Lowered {
        module,
        needs,
        notes,
        instantiations,
        origins,
    } = lower_with_flags(ck, interfaces, opts.lower_all, opts.max_instantiations, opts.flags)?;
    let mut module = module;
    let mut opt_stats = ir::opt::optimize_with(&mut module, opts.opt_level, &opts.inline);
    if let (Some(fo), true) = (&opts.facts, opts.opt_level >= 1) {
        opt_stats.facts = ir::facts::produce(&mut module, *fo);
    }
    let vopts = ir::VerifyOptions {
        allow_user_bridge: opts.custom_runtime.is_some(),
        ..ir::VerifyOptions::default()
    };
    // the Ownership verifier is mandatory on the compiler's own output (stage 8.IR2 S6, spec 11): the extended checks
    // (O-1 on every use, O-2, O-4/O-4b, V-ATTR-3) are errors too, except in the split-generated poll and cancel bodies
    // (spec 5.3). The code generator re-verifies at `Core` only, so the model runs once.
    let errs = ir::host::verify_with_interfaces(&module, ir::VerifyOptions { level: crate::driver::ownership_level(), ..vopts }, interfaces);
    if !errs.is_empty() {
        return Err(Diagnostics(
            errs.iter()
                .take(20)
                .map(|e| Diagnostic::new("OXS-E0702", e.to_string(), None))
                .collect(),
        ));
    }
    // The resource request: the `@limits` attribute of the entry module's `main`, or the project's
    // `[limits]` passed in `opts`; both at once is a conflict, never a silent winner.
    let from_attr = oxiscript_check::limits_attr::request_of_module(&oxiscript_syntax::parse_module(src).0, src);
    let limits = match (from_attr, opts.limits.filter(|l| !l.is_empty())) {
        (Some(_), Some(_)) => {
            return Err(Diagnostics(vec![Diagnostic::new(
                "OXS-E0431",
                "the program asks for resources twice: `@limits` on `main` and `[limits]` in oxi.toml".to_string(),
                None,
            )]));
        }
        (a, b) => a.or(b),
    };
    let copts = oxiscript_wasm::CompileOptions {
        limits,
        interfaces: interfaces.to_vec(),
        needs: Some(needs.clone()),
        verify: vopts,
        runtime: opts.runtime,
        validate_output: opts.validate_output,
        target: opts.target,
        debug_runtime: opts.debug_runtime,
        opt: opts.opt_level,
        rust_crates: oxiscript_check::rust_crates_allowed(src, &opts.rust),
        instrument_fuel: opts.instrument_fuel,
        reuse_locals: opts.reuse_locals,
        pipeline: opts.pipeline,
        record_origins: opts.record_origins,
        custom_runtime: opts.custom_runtime.clone(),
        ..oxiscript_wasm::CompileOptions::default()
    };
    let mut notes = notes;
    let compiled = oxiscript_wasm::compile_with_stats(&module, &copts).map_err(|d| convert_wasm_at(&d, &origins))?;
    let (mut wasm, ir_origins) = (compiled.wasm, compiled.origins);
    // The isolate entries of the module, one name per line (stage 8.4, D-64): the host numbers them by position.
    if let Some(a) = module.attrs.iter().find(|a| a.name == "isolates") {
        append_custom_section(&mut wasm, "oxi.isolates", a.args.join("\n").as_bytes());
    }
    if let Some(budget_mib) = limits.and_then(|l| l.module_mib) {
        let budget_bytes = (budget_mib as usize).saturating_mul(1024 * 1024);
        if wasm.len() > budget_bytes {
            let excess_bytes = wasm.len() - budget_bytes;
            #[allow(clippy::cast_precision_loss)]
            let mib = format!("{:.2}", wasm.len() as f64 / 1_048_576.0);
            #[allow(clippy::cast_precision_loss)]
            let excess_mib = format!("{:.2}", excess_bytes as f64 / 1_048_576.0);
            let bytes_s = wasm.len().to_string();
            let budget_s = budget_mib.to_string();
            let excess_s = excess_bytes.to_string();
            let msg = oxiscript_abi::codes::lookup("OXS-W0432").map_or_else(
                || {
                    format!(
                        "module size is {bytes_s} bytes ({mib} MiB), exceeding the {budget_s} MiB budget by {excess_s} bytes ({excess_mib} MiB)"
                    )
                },
                |c| {
                    oxiscript_abi::codes::render(
                        &c.message,
                        &[
                            ("bytes", &bytes_s),
                            ("mib", &mib),
                            ("budget_mib", &budget_s),
                            ("excess_bytes", &excess_s),
                            ("excess_mib", &excess_mib),
                        ],
                    )
                },
            );
            notes.push(Diagnostic::new("OXS-W0432", msg, main_limits_span(src)));
        }
    }
    Ok(CompileOutput {
        wasm,
        module,
        needs,
        notes,
        instantiations,
        opt_stats,
        ir_origins,
    })
}

/// Check, lower, verify and compile a single source file to Wasm bytes. Notes of the lowering are dropped;
/// use [`compile_source_with_notes`] to see them (today the lowering produces none: unfit exports are
/// type errors in 8.T).
pub fn compile_source(src: &str, interfaces: &[Interface], opts: &Options) -> Result<Vec<u8>, Diagnostics> {
    compile_source_with_notes(src, interfaces, opts).map(|(w, _)| w)
}

/// Like [`compile_source`], also returning the lowering notes (warnings).
pub fn compile_source_with_notes(src: &str, interfaces: &[Interface], opts: &Options) -> Result<(Vec<u8>, Vec<Diagnostic>), Diagnostics> {
    compile_program("", src, &mut NoLoader, interfaces, opts).map(|o| (o.wasm, o.notes))
}

/// Like [`compile_source`], returning the full [`CompileOutput`] (Wasm, IR module, and stats).
pub fn compile_source_output(src: &str, interfaces: &[Interface], opts: &Options) -> Result<CompileOutput, Diagnostics> {
    compile_program("", src, &mut NoLoader, interfaces, opts)
}
