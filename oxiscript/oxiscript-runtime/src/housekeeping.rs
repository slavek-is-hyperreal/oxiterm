//! Incremental host-driven cycle collection state machine (`docs/oxiscript/abi.md` section 4).
//!
//! Shared between [`crate::Runtime`] (wasmi) and `oxiscript-native-host` (native w2c2) so both
//! executors run the exact same deferred-destruction draining, step sizing, cooldown, and backoff
//! policy between guest turns (BA-2b2-09).

use crate::limits::Limits;

/// Fuel the host assumes one collector work unit (an edge visit) may cost, in the worst case of
/// the linked runtime including its debug flavour.
pub const GC_FUEL_PER_UNIT: u64 = 500;
/// Fixed fuel added to every collector call (entry, stat queries).
pub const GC_STEP_FUEL_BASE: u64 = 10_000;
/// Smallest / first step size in work units.
pub const GC_UNITS_MIN: u32 = 4096;
/// Turns to leave over-budget candidates alone after a full-budget step failed.
pub const GC_COOLDOWN_TURNS: u32 = 64;
pub const GC_COOLDOWN_MAX: u32 = 1024;
/// Steps of one housekeeping turn (the fuel budget usually ends it sooner).
pub const GC_MAX_STEPS_PER_TURN: u32 = 64;
/// The fuel limit of a step is a backstop this many times the planned `units * GC_FUEL_PER_UNIT`.
pub const GC_BACKSTOP_FACTOR: u64 = 4;
/// Linear-memory growth (pages) since the last pass that triggers a pass.
pub const GC_PAGE_GROWTH: usize = 4;

pub const STAT_PENDING: u32 = 0;
pub const STAT_CANDIDATES: u32 = 1;
pub const STAT_GC_WANTED: u32 = 5;

/// One guest call requested by the housekeeping state machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HkOp {
    /// Call `oxi_collect_stat(key)` with `fuel_budget`.
    Stat { key: u32, fuel_budget: u64 },
    /// Call `oxi_collect_step(units)` with `fuel_budget`.
    Step { units: u32, fuel_budget: u64 },
}

#[derive(Clone, Copy, Debug)]
enum Phase {
    Idle,
    DrainStatInitial,
    DrainAfterStep,
    DrainStatLoop,
    CheckWanted,
    CheckPressureCands,
    CheckPressurePending,
    StartSteps,
    AfterStep { units: u32 },
    AfterStepCands {
        units: u32,
        more: bool,
        deferred: bool,
        step_fuel: u64,
    },
}

/// Persistent per-instance housekeeping state and per-turn state machine.
#[derive(Clone, Debug)]
pub struct Housekeeping {
    last_gc_pages: usize,
    active: bool,
    units: u32,
    cooldown: u32,
    backoff: u32,

    // Per-turn transient state.
    phase: Phase,
    budget: u64,
    cap_units: u32,
    spent: u64,
    pressure_or_growth: bool,
    drain_units: u32,
    cands: u32,
    productive: bool,
    round: u32,
}

impl Housekeeping {
    #[must_use]
    pub fn new(init_pages: usize) -> Self {
        Self {
            last_gc_pages: init_pages,
            active: false,
            units: GC_UNITS_MIN,
            cooldown: 0,
            backoff: GC_COOLDOWN_TURNS,
            phase: Phase::Idle,
            budget: 0,
            cap_units: GC_UNITS_MIN,
            spent: 0,
            pressure_or_growth: false,
            drain_units: 64,
            cands: 0,
            productive: false,
            round: 0,
        }
    }

    pub fn set_last_gc_pages(&mut self, pages: usize) {
        self.last_gc_pages = pages;
    }

    /// Fuel backstop for one `oxi_collect_step(units)` call.
    #[must_use]
    pub fn step_fuel_budget(units: u32) -> u64 {
        u64::from(units)
            .saturating_mul(GC_FUEL_PER_UNIT)
            .saturating_mul(GC_BACKSTOP_FACTOR)
            + GC_STEP_FUEL_BASE
    }

    /// Start one housekeeping turn after a successful guest entry.
    pub fn begin_turn(&mut self, pages: usize, limits: &Limits) -> Option<HkOp> {
        let max_pages = limits.max_memory_pages as usize;
        let mem_pressure = max_pages > 0 && pages * 2 >= max_pages;
        let grown = pages > self.last_gc_pages.saturating_add(GC_PAGE_GROWTH);
        self.pressure_or_growth = grown || mem_pressure;
        self.budget = match limits.gc_budget_fuel {
            0 => limits.pump_fuel.max(limits.fuel_per_call),
            b => b,
        };
        self.cap_units = u32::try_from(self.budget / GC_FUEL_PER_UNIT)
            .unwrap_or(u32::MAX)
            .max(GC_UNITS_MIN);
        self.spent = 0;
        self.cands = 0;
        self.productive = false;
        self.round = 0;
        self.phase = Phase::DrainStatInitial;
        Some(HkOp::Stat {
            key: STAT_PENDING,
            fuel_budget: GC_STEP_FUEL_BASE,
        })
    }

    /// Advance the housekeeping turn with the `(ret, fuel_used)` from the previous [`HkOp`] and
    /// the current linear memory `pages`.
    pub fn advance(&mut self, ret: i32, fuel_used: u64, pages: usize) -> Option<HkOp> {
        match self.phase {
            Phase::Idle => None,
            Phase::DrainStatInitial => {
                let pending = ret.max(0) as u32;
                self.drain_units = pending.max(64);
                self.continue_drain(pending)
            }
            Phase::DrainAfterStep => {
                self.spent = self.spent.saturating_add(fuel_used);
                self.phase = Phase::DrainStatLoop;
                Some(HkOp::Stat {
                    key: STAT_PENDING,
                    fuel_budget: GC_STEP_FUEL_BASE,
                })
            }
            Phase::DrainStatLoop => {
                let pending = ret.max(0) as u32;
                self.drain_units = self.drain_units.saturating_mul(2);
                self.continue_drain(pending)
            }
            Phase::CheckWanted => {
                let wanted = ret != 0;
                if !wanted {
                    if !self.pressure_or_growth {
                        self.phase = Phase::Idle;
                        return None;
                    }
                    self.phase = Phase::CheckPressureCands;
                    return Some(HkOp::Stat {
                        key: STAT_CANDIDATES,
                        fuel_budget: GC_STEP_FUEL_BASE,
                    });
                }
                self.active = false;
                self.phase = Phase::StartSteps;
                Some(HkOp::Stat {
                    key: STAT_CANDIDATES,
                    fuel_budget: GC_STEP_FUEL_BASE,
                })
            }
            Phase::CheckPressureCands => {
                self.cands = ret.max(0) as u32;
                self.phase = Phase::CheckPressurePending;
                Some(HkOp::Stat {
                    key: STAT_PENDING,
                    fuel_budget: GC_STEP_FUEL_BASE,
                })
            }
            Phase::CheckPressurePending => {
                let pending = ret.max(0) as u32;
                if self.cands == 0 && pending == 0 {
                    self.last_gc_pages = pages;
                    self.phase = Phase::Idle;
                    return None;
                }
                self.active = false;
                self.phase = Phase::StartSteps;
                Some(HkOp::Stat {
                    key: STAT_CANDIDATES,
                    fuel_budget: GC_STEP_FUEL_BASE,
                })
            }
            Phase::StartSteps => {
                self.cands = ret.max(0) as u32;
                self.productive = false;
                self.round = 0;
                self.next_round(pages)
            }
            Phase::AfterStep { units } => {
                self.spent = self.spent.saturating_add(fuel_used);
                let bits = ret as u32;
                let more = (bits & 1) != 0;
                let deferred = (bits & 2) != 0;
                self.phase = Phase::AfterStepCands {
                    units,
                    more,
                    deferred,
                    step_fuel: fuel_used,
                };
                Some(HkOp::Stat {
                    key: STAT_CANDIDATES,
                    fuel_budget: GC_STEP_FUEL_BASE,
                })
            }
            Phase::AfterStepCands {
                units,
                more,
                deferred,
                step_fuel,
            } => {
                let now = ret.max(0) as u32;
                let shrank = now < self.cands;
                self.cands = now;
                self.productive |= shrank;
                if more || deferred {
                    let burned = step_fuel >= u64::from(units) * GC_FUEL_PER_UNIT / 2;
                    if (!shrank && burned) || (deferred && !more) {
                        if units >= self.cap_units {
                            self.cooldown = self.backoff;
                            self.backoff = self.backoff.saturating_mul(2).min(GC_COOLDOWN_MAX);
                            self.units = GC_UNITS_MIN;
                            return self.finish_turn(pages);
                        }
                        self.units = units.saturating_mul(4).min(self.cap_units);
                        if deferred && !more {
                            self.active = true;
                            return self.finish_turn(pages);
                        }
                    }
                    return self.next_round(pages);
                }
                self.units = GC_UNITS_MIN;
                self.finish_turn(pages)
            }
        }
    }

    fn continue_drain(&mut self, pending: u32) -> Option<HkOp> {
        if pending > 0 {
            let left_units =
                u32::try_from(self.budget.saturating_sub(self.spent) / GC_FUEL_PER_UNIT)
                    .unwrap_or(u32::MAX);
            if left_units >= 64 {
                let units = self.drain_units.min(left_units).min(self.cap_units);
                self.phase = Phase::DrainAfterStep;
                return Some(HkOp::Step {
                    units,
                    fuel_budget: Self::step_fuel_budget(units),
                });
            }
        }
        self.enter_policy()
    }

    fn enter_policy(&mut self) -> Option<HkOp> {
        if self.cooldown > 0 {
            self.cooldown -= 1;
            if !self.pressure_or_growth {
                self.phase = Phase::Idle;
                return None;
            }
        }
        if !self.active {
            self.phase = Phase::CheckWanted;
            return Some(HkOp::Stat {
                key: STAT_GC_WANTED,
                fuel_budget: GC_STEP_FUEL_BASE,
            });
        }
        self.active = false;
        self.phase = Phase::StartSteps;
        Some(HkOp::Stat {
            key: STAT_CANDIDATES,
            fuel_budget: GC_STEP_FUEL_BASE,
        })
    }

    fn next_round(&mut self, pages: usize) -> Option<HkOp> {
        if self.round >= GC_MAX_STEPS_PER_TURN {
            return self.finish_turn(pages);
        }
        let left_units =
            u32::try_from(self.budget.saturating_sub(self.spent) / GC_FUEL_PER_UNIT)
                .unwrap_or(u32::MAX);
        if left_units < 64 {
            self.active = true;
            return self.finish_turn(pages);
        }
        let units = self.units.min(left_units).min(self.cap_units);
        self.round += 1;
        self.phase = Phase::AfterStep { units };
        Some(HkOp::Step {
            units,
            fuel_budget: Self::step_fuel_budget(units),
        })
    }

    fn finish_turn(&mut self, pages: usize) -> Option<HkOp> {
        if self.productive {
            self.backoff = GC_COOLDOWN_TURNS;
        }
        self.last_gc_pages = pages;
        self.phase = Phase::Idle;
        None
    }
}
