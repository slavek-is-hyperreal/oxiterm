//! Resource limits. Everything a script can consume is bounded by one of
//! these numbers; the defaults suit a UI script on a desktop host.

#[derive(Clone, Debug)]
pub struct Limits {
    /// Largest accepted `.wasm` (bytes), checked before any parsing (`None` = no limit).
    /// Embedders default to `None` (off, D-61); shared hosts such as the playground and
    /// OxiUI page scripts set an explicit ceiling (default 8 MiB).
    pub max_module_bytes: Option<usize>,
    /// Fuel for every guest entry (`oxi_init`, a callback, an export, a tick,
    /// a release). Fuel is reset at each entry, never carried over.
    pub fuel_per_call: u64,
    /// Fuel charged for every host (import) call, on top of the guest
    /// instructions that led to it.
    pub host_call_fuel: u64,
    /// One unit of fuel per this many bytes copied across the boundary
    /// (arguments and results). Must be >= 1.
    pub bytes_per_fuel: u64,
    /// Linear memory ceiling in 64 KiB pages (initial size included).
    pub max_memory_pages: u32,
    /// Largest table (elements).
    pub max_table_elements: u32,
    /// Call depth (Wasm frames).
    pub max_recursion_depth: usize,
    /// Value stack height limit (engine cells).
    pub max_stack_height: usize,
    /// Live instances per [`crate::Host`], counting the transient second
    /// instance during a reload.
    pub max_instances: usize,
    /// Largest string/bytes the host copies in either direction in one call.
    pub max_host_payload: u32,
    /// Callbacks delivered per [`crate::Runtime::pump`] (a watcher that
    /// writes the state it watches would otherwise loop forever).
    pub max_events_per_pump: usize,
    /// Aggregate budget of one `pump`: it stops starting new guest entries
    /// once this much fuel was spent (the first entry always runs, so a pump
    /// always makes progress). Leftovers carry to the next pump; events and
    /// releases alternate, so neither starves the other.
    pub pump_fuel: u64,
    /// Wall-time cap of one pump in microseconds (0 = off). Needs a clock
    /// (`Host::set_clock`); makes pump non-deterministic, leave it unset in
    /// deterministic tests.
    pub pump_wall_micros: u64,
    /// Wall-time cap of a single guest invocation in microseconds (0 = off).
    /// Checked at host-call boundaries, between bounded fuel slices (every
    /// 10 000 fuel units during pure compute via resumable execution), and on
    /// return using the host clock (`HostOptions::clock`); exceeding it traps
    /// and poisons the instance.
    pub call_wall_micros: u64,
    /// Bound of the release queue (guest closures the host dropped).
    pub max_pending_releases: usize,
    /// Largest `oxi.manifest` section.
    pub max_manifest_bytes: usize,
    /// Fuel metering as a *limit* is off (stage 8.Lim, D-44): no call ever runs out of fuel. NEVER
    /// the default. The engine keeps counting instructions only to tick the wall clock (a
    /// Wasm engine cannot interrupt a loop without it), so the wall-clock limit
    /// (`call_wall_micros`, forced to `unlimited_wall_micros` when it is 0) and the memory limit
    /// always stay; a host without a clock refuses to build such an instance (`OXS-E0432`).
    /// Set by the operator here, or granted to a program that asked for `fuel: "unlimited"` when
    /// [`LimitsPolicy::allow_unlimited`] says so.
    pub unlimited_fuel: bool,
    /// Wall-time cap of one guest call (microseconds) applied when fuel is unlimited and
    /// `call_wall_micros` is 0. Must be at least 1.
    pub unlimited_wall_micros: u64,
    /// Fuel budget of the host's cycle-collection housekeeping between turns. 0 = derive it from
    /// `pump_fuel.max(fuel_per_call)`. Set by the loader when fuel is unlimited, so housekeeping
    /// (plain bounded calls without a wall-clock tick) stays finite whatever the program asked for.
    pub gc_budget_fuel: u64,
    /// MEASUREMENT ONLY (OxiPerf, D-50): build the engine without fuel metering at all, to measure what
    /// metering costs. No call can run out of fuel, nothing is counted (`last_fuel_used` is 0) and there
    /// is no wall-clock tick, so a host with this switch refuses every module (`OXS-E0432`) when
    /// `call_wall_micros` or `unlimited_fuel` is set: it could not keep that promise. Exists only with
    /// the `bench-unmetered` Cargo feature, which only `oxiscript-perf` enables; never deserialised,
    /// never set by a request or a policy (BAD ACTOR NF-01..NF-03).
    #[cfg(feature = "bench-unmetered")]
    #[doc(hidden)]
    pub bench_no_fuel_metering: bool,
}

impl Limits {
    /// Whether the engine runs without fuel metering (always false without the `bench-unmetered` feature).
    #[inline]
    #[cfg_attr(not(feature = "bench-unmetered"), allow(clippy::unused_self))]
    pub(crate) fn unmetered(&self) -> bool {
        #[cfg(feature = "bench-unmetered")]
        {
            self.bench_no_fuel_metering
        }
        #[cfg(not(feature = "bench-unmetered"))]
        {
            false
        }
    }
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_module_bytes: None,
            fuel_per_call: 10_000_000,
            host_call_fuel: 200,
            bytes_per_fuel: 16,
            max_memory_pages: 256, // 16 MiB
            max_table_elements: 10_000,
            max_recursion_depth: 512,
            // BA-2b2r2-08: bytes; 512 frames of the largest admitted frame (MAX_FRAME_VALUES values, 8 bytes each) with a factor 2
            // for wasmi's own per-frame cells, so the depth counter is always reached before the value stack
            max_stack_height: 2 * (oxiscript_abi::exports::MAX_RECURSION_DEPTH as usize) * (oxiscript_abi::exports::MAX_FRAME_VALUES as usize) * 8,
            max_instances: 16,
            max_host_payload: 64 * 1024,
            max_events_per_pump: 256,
            pump_fuel: 30_000_000,
            pump_wall_micros: 50_000,
            call_wall_micros: 0,
            max_pending_releases: 1024,
            max_manifest_bytes: 4096,
            unlimited_fuel: false,
            unlimited_wall_micros: 60_000_000,
            gc_budget_fuel: 0,
            #[cfg(feature = "bench-unmetered")]
            bench_no_fuel_metering: false,
        }
    }
}

/// What the host does with a request above its maxima (or one it cannot honour, such as unlimited
/// fuel without a clock). A request is only ever *granted up to* the maximum, in every mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PolicyMode {
    /// Refuse the program with `OXS-E0432` (the default: the author learns at once).
    #[default]
    Refuse,
    /// Grant the maximum silently (the decision still records what was asked).
    Grant,
    /// Grant the maximum and report `OXS-W0430` with the requested and granted values.
    GrantLess,
}

/// The host's side of a resource request: maxima and what to do above them. The default derives
/// from the host's [`Limits`] (a program may ask for less than the host default, never for more)
/// and never allows unlimited fuel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LimitsPolicy {
    pub max_fuel_per_call: u64,
    pub max_pump_fuel: u64,
    pub max_memory_pages: u32,
    /// A request for `fuel: "unlimited"` may be granted (needs a clock; see
    /// [`Limits::unlimited_fuel`]). Off by default and in every shared host.
    pub allow_unlimited: bool,
    pub mode: PolicyMode,
}

impl LimitsPolicy {
    /// Maxima equal to `l` (requests can only lower), unlimited not allowed, mode `Refuse`.
    pub fn from_limits(l: &Limits) -> LimitsPolicy {
        LimitsPolicy {
            max_fuel_per_call: l.fuel_per_call,
            max_pump_fuel: l.pump_fuel,
            max_memory_pages: l.max_memory_pages,
            allow_unlimited: false,
            mode: PolicyMode::Refuse,
        }
    }
}

/// Severity of a [`LimitNotice`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeLevel {
    /// Information the operator should see (unlimited fuel is on).
    Notice,
    /// A request was granted in part (`OXS-W0430`).
    Warning,
}

/// One thing the loader tells the embedder about the limits of a new instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LimitNotice {
    pub level: NoticeLevel,
    /// `OXS-W0430` for a partial grant; `None` for the unlimited-fuel start-up notice.
    pub code: Option<&'static str>,
    pub message: String,
}

/// The loader's decision for one module.
#[derive(Clone, Debug)]
pub struct LimitsDecision {
    pub effective: Limits,
    pub notices: Vec<LimitNotice>,
}

const PAGE_BYTES: u64 = 65_536;

/// `64 MiB`, or `1280 KiB` when the size is not a whole number of MiB.
fn mem_text(pages: u32) -> String {
    use oxiscript_abi::limits::PAGES_PER_MIB;
    if pages.is_multiple_of(PAGES_PER_MIB) {
        format!("{} MiB", pages / PAGES_PER_MIB)
    } else {
        format!("{} KiB", u64::from(pages) * PAGE_BYTES / 1024)
    }
}

/// Compare a request with the policy. `base` is the host's own limits (what a program without a
/// request gets); `has_clock` says whether wall-clock limits can be enforced. `Err` is the text of
/// the refusal (`OXS-E0432`), naming the requested and the allowed value.
pub fn decide(
    policy: &LimitsPolicy,
    base: &Limits,
    req: Option<&oxiscript_abi::limits::LimitsRequest>,
    has_clock: bool,
) -> Result<LimitsDecision, String> {
    use oxiscript_abi::limits::{FuelRequest, PAGES_PER_MIB};
    let mut eff = base.clone();
    let mut notices: Vec<LimitNotice> = Vec::new();
    let mut shortfalls: Vec<String> = Vec::new();
    // `unlimited` needs the wall clock to stay enforceable
    let unlimited_ok = |why_not: &mut Option<String>| -> bool {
        if !has_clock {
            *why_not = Some("this host has no clock, so an unlimited run could not be stopped by the wall-clock limit".into());
            return false;
        }
        if !policy.allow_unlimited {
            *why_not = Some("this host does not allow unlimited fuel (the maximum is ".to_string() + &policy.max_fuel_per_call.to_string() + ")");
            return false;
        }
        true
    };
    if let Some(r) = req {
        match r.fuel {
            Some(FuelRequest::Finite(n)) if n <= policy.max_fuel_per_call => eff.fuel_per_call = n,
            Some(FuelRequest::Finite(n)) => {
                shortfalls.push(format!("fuel {n}, this host allows at most {}", policy.max_fuel_per_call));
                eff.fuel_per_call = policy.max_fuel_per_call;
            }
            Some(FuelRequest::Unlimited) => {
                let mut why = None;
                if unlimited_ok(&mut why) {
                    eff.unlimited_fuel = true;
                } else {
                    shortfalls.push(format!("fuel unlimited, {}", why.unwrap_or_default()));
                    eff.fuel_per_call = policy.max_fuel_per_call;
                }
            }
            None => {}
        }
        if let Some(n) = r.pump_fuel {
            if n <= policy.max_pump_fuel {
                eff.pump_fuel = n;
            } else {
                shortfalls.push(format!("pump_fuel {n}, this host allows at most {}", policy.max_pump_fuel));
                eff.pump_fuel = policy.max_pump_fuel;
            }
        }
        if let Some(mib) = r.memory_mib {
            let pages = u64::from(mib) * u64::from(PAGES_PER_MIB);
            if pages <= u64::from(policy.max_memory_pages) {
                eff.max_memory_pages = pages as u32;
            } else {
                let allowed = mem_text(policy.max_memory_pages);
                shortfalls.push(format!("memory {mib} MiB, this host allows at most {allowed}"));
                eff.max_memory_pages = policy.max_memory_pages;
            }
        }
    }
    if !shortfalls.is_empty() {
        match policy.mode {
            PolicyMode::Refuse => return Err(shortfalls.join("; ")),
            PolicyMode::Grant => {}
            PolicyMode::GrantLess => notices.push(LimitNotice {
                level: NoticeLevel::Warning,
                code: Some("OXS-W0430"),
                message: format!("{}; granted the host maximum instead", shortfalls.join("; ")),
            }),
        }
    }
    if eff.unlimited_fuel {
        // The invariant of D-44: unlimited fuel never runs without a wall-clock limit.
        if !has_clock {
            return Err("fuel unlimited, but this host has no clock, so the wall-clock limit could not be enforced".into());
        }
        if eff.call_wall_micros == 0 {
            eff.call_wall_micros = base.unlimited_wall_micros.max(1);
        }
        // housekeeping keeps the finite budget of the host (it has no timer tick of its own)
        eff.gc_budget_fuel = base.pump_fuel.max(base.fuel_per_call).min(1 << 40);
        eff.fuel_per_call = u64::MAX;
        eff.pump_fuel = u64::MAX;
        // one pump is bounded in aggregate too: its entries each get a wall cap, and together at most this
        if eff.pump_wall_micros == 0 {
            eff.pump_wall_micros = eff.call_wall_micros;
        }
        notices.push(LimitNotice {
            level: NoticeLevel::Notice,
            code: None,
            message: format!(
                "fuel is UNLIMITED for this program: no instruction budget; the wall-clock limit ({} ms per call) and the memory limit ({}) still apply",
                eff.call_wall_micros / 1000,
                mem_text(eff.max_memory_pages)
            ),
        });
    }
    Ok(LimitsDecision { effective: eff, notices })
}
