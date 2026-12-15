//! The choice log (AS-61, AS-62, AS-59).
//!
//! Every explicit choice of a program (at this layer only `try_send`; `select` arms and `tryScope`
//! come with the async lowering and use the same entry) appends one entry. The log is **on by
//! default**; the programmer turns it off in `oxi.toml` (`[runtime] choice_log = false`, Q-ASYNC-9),
//! never in the source. `oxi run --replay LOG` feeds the recorded choices back: a recorded choice that
//! cannot be honoured is a **divergence report**, not a trap.
//!
//! Entries are keyed by `(isolate path, ordinal of the choice inside that isolate)`. An isolate's own
//! sequence of choices is deterministic for a Kahn-clean rest of the program, so the key does not
//! depend on how the isolates were interleaved.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

/// First line of the text form.
pub const LOG_HEADER: &str = "oxi-choice-log 1";
/// Recording stops (and says so) at this many entries; a longer log is not a usable replay anyway.
pub const MAX_LOG_ENTRIES: usize = 1 << 20;
/// Largest log text `parse` accepts.
pub const MAX_LOG_TEXT: usize = 64 * 1024 * 1024;

/// What kind of choice an entry records.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChoiceKind {
    /// `tx.trySend`: chosen 0 = sent, 1 = busy (queue full), 2 = closed.
    TrySend,
    /// `select`: chosen = index of the arm that fired (reserved for the async lowering).
    Select,
}

impl ChoiceKind {
    pub fn name(self) -> &'static str {
        match self {
            ChoiceKind::TrySend => "try_send",
            ChoiceKind::Select => "select",
        }
    }

    fn parse(s: &str) -> Option<ChoiceKind> {
        match s {
            "try_send" => Some(ChoiceKind::TrySend),
            "select" => Some(ChoiceKind::Select),
            _ => None,
        }
    }
}

/// `try_send` outcomes (the `chosen` value).
pub const TRY_SEND_OK: i32 = 0;
pub const TRY_SEND_BUSY: i32 = 1;
pub const TRY_SEND_CLOSED: i32 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChoiceEntry {
    /// The isolate's path as printed (`0`, `0.1`).
    pub isolate: String,
    /// Ordinal of this choice inside that isolate, from 0.
    pub n: u64,
    pub kind: ChoiceKind,
    /// Source site (not carried by the ABI yet: 0 = unknown).
    pub site: u32,
    pub chosen: i32,
}

#[derive(Clone, Debug, Default)]
pub struct ChoiceLog {
    enabled: bool,
    entries: Vec<ChoiceEntry>,
    counters: HashMap<String, u64>,
    replay: Option<HashMap<(String, u64), ChoiceEntry>>,
    used: HashSet<(String, u64)>,
    divergences: Vec<String>,
    truncated: bool,
}

impl ChoiceLog {
    /// A log that records (`enabled`) or ignores everything.
    pub fn new(enabled: bool) -> ChoiceLog {
        ChoiceLog { enabled, ..ChoiceLog::default() }
    }

    /// A log that forces the choices of `recorded` and records what happens.
    pub fn replaying(recorded: &ChoiceLog) -> ChoiceLog {
        let map = recorded.entries.iter().map(|e| ((e.isolate.clone(), e.n), e.clone())).collect();
        ChoiceLog { enabled: true, replay: Some(map), ..ChoiceLog::default() }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn entries(&self) -> &[ChoiceEntry] {
        &self.entries
    }

    pub fn is_replay(&self) -> bool {
        self.replay.is_some()
    }

    /// Entries are not ordered across isolates when the network ran in parallel: sorted form for tests
    /// and for the text file, which makes the file itself independent of the schedule.
    pub fn sorted_entries(&self) -> Vec<ChoiceEntry> {
        let mut v = self.entries.clone();
        v.sort_by(|a, b| path_key(&a.isolate).cmp(&path_key(&b.isolate)).then(a.n.cmp(&b.n)));
        v
    }

    /// The forced `chosen` for this isolate's next choice of `kind`, if replaying and recorded. Always
    /// call [`ChoiceLog::record`] afterwards with what actually happened.
    pub fn forced(&mut self, isolate: &str, kind: ChoiceKind) -> Option<i32> {
        let n = *self.counters.get(isolate).unwrap_or(&0);
        let map = self.replay.as_ref()?;
        match map.get(&(isolate.to_string(), n)) {
            Some(e) if e.kind == kind => {
                self.used.insert((isolate.to_string(), n));
                Some(e.chosen)
            }
            Some(e) => {
                let msg = format!("replay divergence: isolate {isolate} choice {n} was `{}` in the log but the program made a `{}` choice", e.kind.name(), kind.name());
                self.divergences.push(msg);
                None
            }
            None => {
                self.divergences.push(format!("replay divergence: isolate {isolate} made choice {n} (`{}`), which the log does not have", kind.name()));
                None
            }
        }
    }

    /// Note that a forced choice could not be honoured.
    pub fn divergence(&mut self, msg: String) {
        self.divergences.push(msg);
    }

    /// Append the choice that was made (also advances the isolate's ordinal; call exactly once per choice).
    pub fn record(&mut self, isolate: &str, kind: ChoiceKind, site: u32, chosen: i32) {
        let n = {
            let c = self.counters.entry(isolate.to_string()).or_insert(0);
            let n = *c;
            *c += 1;
            n
        };
        if !self.enabled {
            return;
        }
        if self.entries.len() >= MAX_LOG_ENTRIES {
            self.truncated = true;
            return;
        }
        self.entries.push(ChoiceEntry { isolate: isolate.to_string(), n, kind, site, chosen });
    }

    /// Divergences found so far plus, at the end of a replay, recorded choices nobody made.
    pub fn finish_divergences(&self) -> Vec<String> {
        let mut out = self.divergences.clone();
        if let Some(map) = &self.replay {
            let mut unused: Vec<&(String, u64)> = map.keys().filter(|k| !self.used.contains(*k)).collect();
            unused.sort_by(|a, b| path_key(&a.0).cmp(&path_key(&b.0)).then(a.1.cmp(&b.1)));
            for (iso, n) in unused {
                out.push(format!("replay divergence: the log has choice {n} of isolate {iso} but the program never made it"));
            }
        }
        if self.truncated {
            out.push(format!("the choice log stopped at {MAX_LOG_ENTRIES} entries"));
        }
        out
    }

    /// Text form, one entry per line, sorted so it does not depend on the schedule.
    pub fn to_text(&self) -> String {
        let mut s = String::new();
        s.push_str(LOG_HEADER);
        s.push('\n');
        for e in self.sorted_entries() {
            let _ = writeln!(s, "choice iso={} n={} kind={} site={} chosen={}", e.isolate, e.n, e.kind.name(), e.site, e.chosen);
        }
        s
    }

    /// Strict parser: unknown lines are errors (a log is evidence, not configuration).
    pub fn parse(text: &str) -> Result<ChoiceLog, String> {
        if text.len() > MAX_LOG_TEXT {
            return Err("choice log is too large".into());
        }
        let mut lines = text.lines();
        if lines.next().map(str::trim) != Some(LOG_HEADER) {
            return Err(format!("not a choice log (the first line must be `{LOG_HEADER}`)"));
        }
        let mut log = ChoiceLog::new(true);
        let mut seen = HashSet::new();
        for (i, line) in lines.enumerate() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let at = |m: &str| format!("choice log line {}: {m}", i + 2);
            let mut it = line.split_whitespace();
            if it.next() != Some("choice") {
                return Err(at("expected `choice ...`"));
            }
            let (mut iso, mut n, mut kind, mut site, mut chosen) = (None, None, None, None, None);
            for kv in it {
                let (k, v) = kv.split_once('=').ok_or_else(|| at("expected key=value"))?;
                match k {
                    "iso" => {
                        if v.is_empty() || !v.chars().all(|c| c.is_ascii_digit() || c == '.') {
                            return Err(at("bad isolate path"));
                        }
                        iso = Some(v.to_string());
                    }
                    "n" => n = Some(v.parse::<u64>().map_err(|_| at("bad n"))?),
                    "kind" => kind = Some(ChoiceKind::parse(v).ok_or_else(|| at("unknown kind"))?),
                    "site" => site = Some(v.parse::<u32>().map_err(|_| at("bad site"))?),
                    "chosen" => chosen = Some(v.parse::<i32>().map_err(|_| at("bad chosen"))?),
                    _ => return Err(at("unknown key")),
                }
            }
            let (Some(iso), Some(n), Some(kind), Some(site), Some(chosen)) = (iso, n, kind, site, chosen) else {
                return Err(at("a key is missing"));
            };
            if !seen.insert((iso.clone(), n)) {
                return Err(at("duplicate entry"));
            }
            if log.entries.len() >= MAX_LOG_ENTRIES {
                return Err(at("too many entries"));
            }
            log.entries.push(ChoiceEntry { isolate: iso, n, kind, site, chosen });
        }
        Ok(log)
    }
}

/// Sort key of a printed path (`0.10` after `0.2`).
pub(crate) fn path_key(s: &str) -> Vec<u32> {
    s.split('.').filter_map(|p| p.parse().ok()).collect()
}
