#![allow(clippy::pedantic)]
//! BAD ACTOR round on the measurement-only switch `Limits::bench_no_fuel_metering` (OxiPerf, D-50).
//! Findings NF-nn in docs/stages/8.Bench/bad-actor-nofuel.md. Fuel off is never a product mode: the
//! switch must not be reachable outside OxiPerf, must not pretend that a wall-clock limit still
//! holds, and must not produce fuel numbers.
//!
//! The tests that set the switch need the `bench-unmetered` feature (the gate runs them with
//! `cargo test -p oxiscript-runtime --features bench-unmetered --test bad_actor_nofuel`). The source
//! scan at the bottom runs in every build.
mod common;

#[cfg(feature = "bench-unmetered")]
mod unmetered {
    use super::common::{Fixture, IMPORT_LOG, LOG};
    use oxiscript_runtime::caps::log::{LogLimits, LogProvider, LogSink};
    use oxiscript_runtime::{decide, Error, Grants, Host, HostOptions, Limits, LimitsPolicy, PolicyMode, Value};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    const BODY: &str = r#"
(func (export "spin") (loop $l (br $l)))
(func (export "count") (param $n i32) (result i32)
  (local $i i32)
  (loop $l
    (local.set $i (i32.add (local.get $i) (i32.const 1)))
    (br_if $l (i32.lt_u (local.get $i) (local.get $n))))
  (local.get $i))
(func (export "grow") (param i32) (result i32) (memory.grow (local.get 0)))
"#;

    fn module(limits_line: Option<&str>) -> Vec<u8> {
        let f = Fixture::new(&[]).body(BODY);
        match limits_line {
            None => f.bytes(),
            Some(l) => {
                let mut g = f.clone();
                g.manifest = Some(format!("{}{l}\n", f.manifest_text()));
                g.bytes()
            }
        }
    }

    fn ticking_clock(step: u64) -> oxiscript_runtime::Clock {
        let t = Arc::new(AtomicU64::new(1000));
        Arc::new(move || t.fetch_add(step, Ordering::SeqCst))
    }

    /// What OxiPerf builds (`child::Wasmi::with_metering(.., false)`).
    fn bench() -> Limits {
        Limits { fuel_per_call: u64::MAX / 4, max_memory_pages: 64, bench_no_fuel_metering: true, ..Limits::default() }
    }

    fn rejected(e: Error) -> (&'static str, String) {
        match e {
            Error::Rejected(r) => (r.code, r.message),
            other => panic!("expected a rejection, got {other:?}"),
        }
    }

    /// NF-01: with metering off the engine never yields `OutOfFuel`, so the resumable slicing that
    /// enforces `call_wall_micros` never gets control: an infinite loop runs forever although the
    /// host asked for a wall-clock limit. The build must be refused instead (no hang is provoked
    /// here: a spinning wasmi thread could not be stopped).
    #[test]
    fn nf01_wall_clock_limit_with_unmetered_engine_is_refused() {
        let h = Host::with_options(
            Limits { call_wall_micros: 50_000, ..bench() },
            HostOptions { clock: Some(ticking_clock(10)), ..HostOptions::default() },
        );
        let (code, msg) = rejected(h.instantiate(&module(None), Grants::none()).err().expect("an unmetered engine cannot enforce a wall-clock limit"));
        assert_eq!(code, "OXS-E0432", "{msg}");
        assert!(msg.contains("wall-clock"), "{msg}");
        assert_eq!(h.live_instances(), 0);
    }

    /// NF-01 (b): an `unlimited_fuel` grant (operator or policy) on top of the switch would print the
    /// notice "the wall-clock limit ... still apply", which is false. Refused, and the notice never
    /// reaches the sink.
    #[test]
    fn nf01_unlimited_fuel_with_unmetered_engine_is_refused() {
        let seen = Arc::new(AtomicU64::new(0));
        let s2 = Arc::clone(&seen);
        let sink: oxiscript_runtime::NoticeSink = Arc::new(move |_n| {
            s2.fetch_add(1, Ordering::SeqCst);
        });
        let policy = LimitsPolicy { allow_unlimited: true, ..LimitsPolicy::from_limits(&bench()) };
        let h = Host::with_options(
            bench(),
            HostOptions { clock: Some(ticking_clock(10)), limits_policy: Some(policy), notice_sink: Some(sink), ..HostOptions::default() },
        );
        let (code, _) = rejected(h.instantiate(&module(Some("limits fuel=unlimited")), Grants::none()).err().expect("refused"));
        assert_eq!(code, "OXS-E0432");
        assert_eq!(seen.load(Ordering::SeqCst), 0, "a refused build printed a limits notice");
        // operator-set unlimited fuel, no request
        let h = Host::with_options(Limits { unlimited_fuel: true, ..bench() }, HostOptions { clock: Some(ticking_clock(10)), ..HostOptions::default() });
        let (code, _) = rejected(h.instantiate(&module(None), Grants::none()).err().expect("refused"));
        assert_eq!(code, "OXS-E0432");
    }

    /// NF-02: with metering off `get_fuel` fails and `unwrap_or(0)` turned "nothing counted" into
    /// "the whole budget was used" (u64::MAX / 4). That number reached `last_fuel_used`, trap
    /// reports, the pump budget and the collector statistics. An unmetered run reports 0.
    #[test]
    fn nf02_unmetered_run_reports_no_fuel() {
        let h = Host::new(bench());
        let mut rt = h.instantiate(&module(None), Grants::none()).expect("loads");
        let r = rt.call_export("count", &[Value::I32(1000)]).expect("runs");
        assert!(matches!(r.first(), Some(Value::I32(1000))));
        assert_eq!(rt.last_fuel_used(), 0, "an unmetered run reported fuel");
    }

    /// Probe (held): the memory limit does not depend on fuel (`StoreLimits`).
    #[test]
    fn probe_memory_limit_holds_without_metering() {
        let h = Host::new(bench());
        let mut rt = h.instantiate(&module(None), Grants::none()).expect("loads");
        let r = rt.call_export("grow", &[Value::I32(1000)]).expect("runs");
        assert!(matches!(r.first(), Some(Value::I32(-1))), "memory grew past the cap: {r:?}");
        assert!(rt.memory_pages() <= 64);
    }

    /// Probe (held): `charge()` returns early only for the fuel part; the host call is still counted,
    /// the wall check order is unchanged and host calls work (engine and per-call config agree).
    #[test]
    fn probe_host_calls_still_counted_without_metering() {
        let sink = LogSink::new(16);
        let h = Host::new(bench());
        h.register(Arc::new(LogProvider::new(Arc::clone(&sink), LogLimits::default()))).unwrap();
        let wasm = Fixture::new(&[LOG])
            .imports(IMPORT_LOG)
            .body("(data (i32.const 3000) \"hello\")")
            .init("(call $log_write (local.get $p0) (i32.const 2) (i32.const 3000) (i32.const 5))")
            .bytes();
        let rt = h.instantiate(&wasm, Grants::all()).expect("loads");
        assert_eq!(sink.lines().len(), 1);
        assert_eq!(rt.host_calls(), 1);
    }

    /// Probe (held): the 8.Lim policy decision neither sets nor drops the switch; it is the host's
    /// own setting carried through `base.clone()`.
    #[test]
    fn probe_policy_decision_carries_the_host_setting() {
        let req = oxiscript_abi::limits::LimitsRequest { memory_mib: Some(1), ..Default::default() };
        let on = decide(&LimitsPolicy::from_limits(&bench()), &bench(), Some(&req), true).expect("granted");
        assert!(on.effective.bench_no_fuel_metering);
        let off = decide(&LimitsPolicy::from_limits(&Limits::default()), &Limits::default(), Some(&req), true).expect("granted");
        assert!(!off.effective.bench_no_fuel_metering);
        // and the policy mode never matters
        for mode in [PolicyMode::Grant, PolicyMode::GrantLess, PolicyMode::Refuse] {
            let p = LimitsPolicy { mode, ..LimitsPolicy::from_limits(&Limits::default()) };
            let d = decide(&p, &Limits::default(), Some(&req), true).expect("granted");
            assert!(!d.effective.bench_no_fuel_metering);
        }
    }
}

/// Probe (held): the default is off.
#[test]
#[cfg(feature = "bench-unmetered")]
fn probe_default_is_metered() {
    assert!(!oxiscript_runtime::Limits::default().bench_no_fuel_metering);
}

/// Probe (held): no program can ask for it: `[limits]` / `@limits` / the manifest know only
/// `fuel`, `pump_fuel` and `memory`; any other key is an error.
#[test]
fn probe_request_cannot_name_the_switch() {
    use oxiscript_abi::limits::{LimitsRequest, RawValue};
    for key in ["bench_no_fuel_metering", "bench-unmetered", "metering", "unmetered", "no_fuel"] {
        let mut r = LimitsRequest::default();
        assert!(r.set(key, &RawValue::Int(Some(1))).is_err(), "`{key}` accepted");
        assert!(r.set(key, &RawValue::Str("true".into())).is_err(), "`{key}` accepted");
    }
}

/// NF-03: the switch was a plain `pub` field on `Limits`, so any embedder (page scripts, the
/// playground, `oxi run`, a future host) could set it with one struct-literal line. It now exists
/// only with the `bench-unmetered` Cargo feature, which only `oxiscript-perf` enables. Because
/// Cargo unifies features in a multi-package build, this scan is the second fence: the identifier
/// and the feature may appear only in the runtime itself and in OxiPerf.
#[test]
fn nf03_switch_is_used_only_by_oxiperf() {
    use std::path::{Path, PathBuf};
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let allowed = [root.join("oxiscript/oxiscript-runtime"), root.join("oxiscript/oxiscript-perf")];
    let mut bad = Vec::new();
    let mut stack: Vec<PathBuf> = vec![root.clone()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if p.is_dir() {
                if name.starts_with('.') || name == "target" || name == "node_modules" {
                    continue;
                }
                stack.push(p);
                continue;
            }
            let is_rs = name.ends_with(".rs");
            let is_toml = name.ends_with(".toml");
            if !is_rs && !is_toml {
                continue;
            }
            if allowed.iter().any(|a| p.starts_with(a)) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&p) else { continue };
            if (is_rs && (text.contains("bench_no_fuel_metering") || text.contains("bench-unmetered")))
                || (is_toml && text.contains("bench-unmetered"))
            {
                bad.push(p.strip_prefix(&root).unwrap_or(&p).display().to_string());
            }
        }
    }
    assert!(bad.is_empty(), "the measurement-only switch is used outside OxiPerf: {bad:?}");
    // and OxiPerf is the one that enables the feature
    let perf = std::fs::read_to_string(root.join("oxiscript/oxiscript-perf/Cargo.toml")).unwrap();
    assert!(perf.contains("bench-unmetered"), "oxiscript-perf does not enable the feature it needs");
    // the runtime never turns it on by default
    let rt = std::fs::read_to_string(root.join("oxiscript/oxiscript-runtime/Cargo.toml")).unwrap();
    let default_line = rt.lines().find(|l| l.trim_start().starts_with("default")).unwrap_or("");
    assert!(!default_line.contains("bench-unmetered"), "the runtime enables the switch by default");
}
