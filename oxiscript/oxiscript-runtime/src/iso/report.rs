//! The deadlock report (AS-80, AS-81): who waits on what, the wait-for cycle, and a hint.
//!
//! Built from the shared state alone, so it does not depend on which thread noticed the deadlock, and
//! sorted by isolate path, so for a Kahn-clean network it is byte-identical under every schedule
//! (AS-58). Source locations (`!file:lo-hi` on the begin call) are not carried by the host ABI yet;
//! the lines say which operation, not which line of source.

use super::network::DeadlockReport;
use super::state::*;
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// One wait: `who` waits for `what`, which can only be done by `on` (an isolate path, if known).
struct Wait {
    who: IsoPath,
    what: String,
    on: Option<IsoPath>,
}

pub(crate) fn build(st: &NetState) -> DeadlockReport {
    let name_of = |p: &IsoPath| -> String {
        st.isolates.iter().find(|m| &m.path == p).map_or_else(String::new, |m| m.name.clone())
    };
    let who = |p: &IsoPath| -> String {
        let n = name_of(p);
        if n.is_empty() {
            format!("isolate #{p}")
        } else {
            format!("isolate #{p} ({n})")
        }
    };
    let mut waits: Vec<Wait> = Vec::new();
    for ch in &st.channels {
        if !ch.pending_sends.is_empty() {
            if let Some(tx) = &ch.tx_owner {
                let (n, rx) = (ch.pending_sends.len(), ch.rx_owner.clone());
                waits.push(Wait {
                    who: tx.clone(),
                    what: format!(
                        "to send on channel {}: full ({} of {}){}",
                        ch.name,
                        ch.queue.len(),
                        ch.capacity,
                        if n > 1 { format!(", {n} sends waiting") } else { String::new() }
                    ),
                    on: rx,
                });
            }
        }
        if !ch.pending_recvs.is_empty() {
            if let Some(rx) = &ch.rx_owner {
                waits.push(Wait {
                    who: rx.clone(),
                    what: format!("to receive on channel {}: empty, the stream is not closed", ch.name),
                    on: ch.tx_owner.clone(),
                });
            }
        }
    }
    for m in st.isolates.iter() {
        if matches!(m.state, IsoState::Running | IsoState::Requested) && !m.cancel {
            if let Some(parent) = &m.awaited_by {
                waits.push(Wait { who: parent.clone(), what: format!("for the end of {}", who(&m.path)), on: Some(m.path.clone()) });
            }
        }
    }
    waits.sort_by(|a, b| a.who.cmp(&b.who).then(a.what.cmp(&b.what)));

    // First wait-for cycle, walking the edges in sorted order.
    let mut edges: BTreeMap<IsoPath, Vec<IsoPath>> = BTreeMap::new();
    for w in &waits {
        if let Some(on) = &w.on {
            edges.entry(w.who.clone()).or_default().push(on.clone());
        }
    }
    let cycle = find_cycle(&edges);

    let mut text = String::new();
    let _ = writeln!(text, "error[OXS-E0880]: deadlock: every isolate of the network waits and nothing outside can wake it");
    for w in &waits {
        let held = match &w.on {
            Some(on) => format!("; the other end is held by {}", who(on)),
            None => String::new(),
        };
        let _ = writeln!(text, "  {} waits {}{}", who(&w.who), w.what, held);
    }
    for ch in &st.channels {
        let pending = ch.pending_sends.len() + ch.pending_recvs.len();
        if pending > 0 {
            let part = |o: &Option<IsoPath>| o.as_ref().map_or("nobody".to_string(), |p| format!("#{p}"));
            let _ = writeln!(
                text,
                "  channel {} (capacity {}, {} queued): sender held by {}, receiver held by {}",
                ch.name,
                ch.capacity,
                ch.queue.len(),
                part(&ch.tx_owner),
                part(&ch.rx_owner)
            );
        }
    }
    if cycle.is_empty() {
        let _ = writeln!(text, "  no cycle: the isolates above wait for an operation nobody will perform");
    } else {
        let names: Vec<String> = cycle.iter().map(|p| format!("#{p}")).collect();
        let _ = writeln!(text, "  cycle: {} wait for each other ({} -> {})", names.join(", "), names.join(" -> "), names[0]);
    }
    let _ = writeln!(text, "  help: start the consumer before awaiting the producer, or read from the channel in the isolate that holds its receiving end");
    DeadlockReport {
        text,
        waits: waits.iter().map(|w| (w.who.to_string(), w.what.clone())).collect(),
        cycle: cycle.iter().map(ToString::to_string).collect(),
    }
}

fn find_cycle(edges: &BTreeMap<IsoPath, Vec<IsoPath>>) -> Vec<IsoPath> {
    for start in edges.keys() {
        let mut path: Vec<IsoPath> = vec![start.clone()];
        let mut seen = std::collections::BTreeSet::new();
        if let Some(c) = dfs(edges, &mut path, &mut seen) {
            return c;
        }
    }
    Vec::new()
}

fn dfs(edges: &BTreeMap<IsoPath, Vec<IsoPath>>, path: &mut Vec<IsoPath>, seen: &mut std::collections::BTreeSet<IsoPath>) -> Option<Vec<IsoPath>> {
    let cur = path.last().cloned()?;
    for next in edges.get(&cur).into_iter().flatten() {
        if let Some(pos) = path.iter().position(|p| p == next) {
            return Some(path[pos..].to_vec());
        }
        if seen.insert(next.clone()) {
            path.push(next.clone());
            if let Some(c) = dfs(edges, path, seen) {
                return Some(c);
            }
            path.pop();
        }
    }
    None
}
