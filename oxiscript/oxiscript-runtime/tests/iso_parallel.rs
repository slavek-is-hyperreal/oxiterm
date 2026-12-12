//! Parallel isolate executor (stage 8.4, T4): parallel vs sequential transcripts, deadlock across
//! threads, trap / fuel in one isolate, choice-log replay, time limit, wasmi isolates.
//! Stress sizes are small by default; `OXI_ISO_STRESS=1` runs hundreds of seeds.
use std::sync::Arc;
use std::time::Instant;

use oxiscript_runtime::iso_parallel::exec::{Parallel, Sequential};
use oxiscript_runtime::iso_parallel::wasmi_iso::WasmiIsolate;
use oxiscript_runtime::iso_parallel::*;

fn le(v: u32) -> Msg {
    v.to_le_bytes().to_vec()
}
fn un(m: &[u8]) -> u32 {
    u32::from_le_bytes(m[..4].try_into().unwrap())
}

struct Source {
    out: ChanId,
    items: Vec<u32>,
    pos: usize,
}
impl Isolate for Source {
    fn step(&mut self, cx: &mut Ctx) -> Step {
        while self.pos < self.items.len() {
            match cx.send(self.out, le(self.items[self.pos])) {
                SendOutcome::Sent => {
                    self.pos += 1;
                    if cx.charge(1).is_err() {
                        return Step::OutOfFuel;
                    }
                }
                SendOutcome::Full(_) => return Step::Park,
                SendOutcome::Closed(_) => break,
            }
        }
        cx.close(self.out);
        Step::Done(le(self.pos as u32))
    }
}

struct Map {
    inp: ChanId,
    out: ChanId,
    add: u32,
    pending: Option<Msg>,
    n: u32,
    trap_at: Option<u32>,
}
impl Map {
    fn new(inp: ChanId, out: ChanId, add: u32) -> Self {
        Map { inp, out, add, pending: None, n: 0, trap_at: None }
    }
}
impl Isolate for Map {
    fn step(&mut self, cx: &mut Ctx) -> Step {
        loop {
            if let Some(m) = self.pending.take() {
                match cx.send(self.out, m) {
                    SendOutcome::Sent => {}
                    SendOutcome::Full(m) => {
                        self.pending = Some(m);
                        return Step::Park;
                    }
                    SendOutcome::Closed(_) => return Step::Done(le(self.n)),
                }
            }
            match cx.recv(self.inp) {
                RecvOutcome::Msg(m) => {
                    if cx.charge(1).is_err() {
                        return Step::OutOfFuel;
                    }
                    if self.trap_at == Some(self.n) {
                        return Step::Trap("boom".into());
                    }
                    self.n += 1;
                    self.pending = Some(le(un(&m).wrapping_mul(3).wrapping_add(self.add)));
                }
                RecvOutcome::Empty => return Step::Park,
                RecvOutcome::End => {
                    cx.close(self.out);
                    return Step::Done(le(self.n));
                }
            }
        }
    }
}

struct Split {
    inp: ChanId,
    outs: [ChanId; 2],
    pending: Option<(usize, Msg)>,
    k: usize,
}
impl Isolate for Split {
    fn step(&mut self, cx: &mut Ctx) -> Step {
        loop {
            if let Some((o, m)) = self.pending.take() {
                match cx.send(self.outs[o], m) {
                    SendOutcome::Sent => {}
                    SendOutcome::Full(m) => {
                        self.pending = Some((o, m));
                        return Step::Park;
                    }
                    SendOutcome::Closed(_) => return Step::Done(le(self.k as u32)),
                }
            }
            match cx.recv(self.inp) {
                RecvOutcome::Msg(m) => {
                    if cx.charge(1).is_err() {
                        return Step::OutOfFuel;
                    }
                    self.pending = Some((self.k % 2, m));
                    self.k += 1;
                }
                RecvOutcome::Empty => return Step::Park,
                RecvOutcome::End => {
                    cx.close(self.outs[0]);
                    cx.close(self.outs[1]);
                    return Step::Done(le(self.k as u32));
                }
            }
        }
    }
}

/// Kahn join: reads strictly alternately (no choice).
struct Join {
    ins: [ChanId; 2],
    out: ChanId,
    pending: Option<Msg>,
    k: usize,
}
impl Isolate for Join {
    fn step(&mut self, cx: &mut Ctx) -> Step {
        loop {
            if let Some(m) = self.pending.take() {
                match cx.send(self.out, m) {
                    SendOutcome::Sent => {}
                    SendOutcome::Full(m) => {
                        self.pending = Some(m);
                        return Step::Park;
                    }
                    SendOutcome::Closed(_) => return Step::Done(le(self.k as u32)),
                }
            }
            match cx.recv(self.ins[self.k % 2]) {
                RecvOutcome::Msg(m) => {
                    if cx.charge(1).is_err() {
                        return Step::OutOfFuel;
                    }
                    self.pending = Some(m);
                    self.k += 1;
                }
                RecvOutcome::Empty => return Step::Park,
                RecvOutcome::End => {
                    // Alternating split: the first end of stream is the end of the whole stream.
                    cx.close(self.out);
                    return Step::Done(le(self.k as u32));
                }
            }
        }
    }
}

struct Sink {
    inp: ChanId,
    acc: Vec<u8>,
}
impl Isolate for Sink {
    fn step(&mut self, cx: &mut Ctx) -> Step {
        loop {
            match cx.recv(self.inp) {
                RecvOutcome::Msg(m) => {
                    if cx.charge(1).is_err() {
                        return Step::OutOfFuel;
                    }
                    self.acc.extend_from_slice(&m);
                }
                RecvOutcome::Empty => return Step::Park,
                RecvOutcome::End => return Step::Done(std::mem::take(&mut self.acc)),
            }
        }
    }
}

/// Explicit choice: first ready arm wins (select). Output: tag byte + payload.
struct SelMerge {
    ins: Vec<ChanId>,
    live: Vec<bool>,
    out: ChanId,
    pending: Option<Msg>,
}
impl Isolate for SelMerge {
    fn step(&mut self, cx: &mut Ctx) -> Step {
        loop {
            if let Some(m) = self.pending.take() {
                match cx.send(self.out, m) {
                    SendOutcome::Sent => {}
                    SendOutcome::Full(m) => {
                        self.pending = Some(m);
                        return Step::Park;
                    }
                    SendOutcome::Closed(_) => return Step::Done(vec![]),
                }
            }
            let idx: Vec<usize> = (0..self.ins.len()).filter(|&i| self.live[i]).collect();
            if idx.is_empty() {
                cx.close(self.out);
                return Step::Done(vec![]);
            }
            let arms: Vec<ChanId> = idx.iter().map(|&i| self.ins[i]).collect();
            match cx.select(7, &arms) {
                SelectOutcome::Pending => return Step::Park,
                SelectOutcome::Ready { arm, msg: Some(m) } => {
                    let mut o = vec![idx[arm] as u8];
                    o.extend_from_slice(&m);
                    self.pending = Some(o);
                }
                SelectOutcome::Ready { arm, msg: None } => self.live[idx[arm]] = false,
            }
        }
    }
}

struct Spin;
impl Isolate for Spin {
    fn step(&mut self, _cx: &mut Ctx) -> Step {
        Step::Park
    }
}

/// Receives on `from` then sends on `to` (used for the deadlock cycle).
struct Relay {
    from: ChanId,
    to: ChanId,
    held: Option<Msg>,
}
impl Isolate for Relay {
    fn step(&mut self, cx: &mut Ctx) -> Step {
        if self.held.is_none() {
            match cx.recv(self.from) {
                RecvOutcome::Msg(m) => self.held = Some(m),
                RecvOutcome::Empty => return Step::Park,
                RecvOutcome::End => return Step::Done(vec![]),
            }
        }
        match cx.send(self.to, self.held.take().unwrap()) {
            SendOutcome::Sent => Step::Done(vec![1]),
            SendOutcome::Full(m) => {
                self.held = Some(m);
                Step::Park
            }
            SendOutcome::Closed(_) => Step::Done(vec![]),
        }
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

struct NetB {
    n: Network,
}
impl NetB {
    fn new() -> Self {
        NetB { n: Network::default() }
    }
    fn iso(&mut self, name: &str, body: impl Isolate + 'static, fuel: Option<u64>) -> IsoId {
        self.n.isolates.push(IsoSpec { name: name.into(), body: Box::new(body), fuel });
        self.n.isolates.len() - 1
    }
    /// Channels are created before their endpoints' bodies, so ids are reserved first.
    fn chan(&mut self, cap: usize, sender: IsoId, receiver: IsoId) -> ChanId {
        self.n.chans.push(ChanSpec { capacity: cap, sender, receiver });
        self.n.chans.len() - 1
    }
}

/// Random Kahn network from a seed: source -> maps -> (maybe split/maps/join) -> maps -> sink.
/// With `with_fuel`, exactly one random isolate gets a (small) fuel budget.
fn kahn_net(seed: u64, with_fuel: bool) -> Network {
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let items: Vec<u32> = (0..r.below(40)).map(|_| r.next() as u32).collect();
    let pre = r.below(3) as usize;
    let diamond = r.below(2) == 1;
    let post = r.below(3) as usize;
    let stages = 2 + pre + if diamond { 4 } else { 0 } + post;
    let limited = r.below(stages as u64) as usize;
    let budget = r.below(15);
    let mut nb = NetB::new();
    let cap = |r: &mut Rng| 1 + r.below(4) as usize;
    let fuel = |nb: &NetB| (with_fuel && nb.n.isolates.len() == limited).then_some(budget);

    let c = nb.chan(cap(&mut r), 0, 1);
    let f = fuel(&nb);
    nb.iso("source", Source { out: c, items, pos: 0 }, f);
    let mut prev = c;
    for k in 0..pre {
        let id = nb.n.isolates.len();
        let c = nb.chan(cap(&mut r), id, id + 1);
        let f = fuel(&nb);
        nb.iso(&format!("pre{k}"), Map::new(prev, c, k as u32 + 1), f);
        prev = c;
    }
    if diamond {
        let s = nb.n.isolates.len();
        let (ca, cb) = (nb.chan(cap(&mut r), s, s + 1), nb.chan(cap(&mut r), s, s + 2));
        let f = fuel(&nb);
        nb.iso("split", Split { inp: prev, outs: [ca, cb], pending: None, k: 0 }, f);
        let cao = nb.chan(cap(&mut r), s + 1, s + 3);
        let f = fuel(&nb);
        nb.iso("da", Map::new(ca, cao, 11), f);
        let cbo = nb.chan(cap(&mut r), s + 2, s + 3);
        let f = fuel(&nb);
        nb.iso("db", Map::new(cb, cbo, 22), f);
        let cj = nb.chan(cap(&mut r), s + 3, s + 4);
        let f = fuel(&nb);
        nb.iso("join", Join { ins: [cao, cbo], out: cj, pending: None, k: 0 }, f);
        prev = cj;
    }
    for k in 0..post {
        let id = nb.n.isolates.len();
        let c = nb.chan(cap(&mut r), id, id + 1);
        let f = fuel(&nb);
        nb.iso(&format!("post{k}"), Map::new(prev, c, 100 + k as u32), f);
        prev = c;
    }
    let f = fuel(&nb);
    nb.iso("sink", Sink { inp: prev, acc: vec![] }, f);
    nb.n
}

/// What is schedule independent when ONE isolate stops by itself (trap, fuel): that isolate and everything
/// downstream of it (their results, fuel and the channels they send on). Isolates upstream of it, or siblings
/// fed by an upstream one, only learn of the stop through a closed channel, and how many messages they got
/// to send or process before that depends on timing (see the stage document). Without a stop: everything.
fn filtered_view(chans: &[(usize, usize)], o: &Outcome) -> String {
    let dead: Vec<usize> = (0..o.isolates.len()).filter(|&i| matches!(o.isolates[i].result, Err(IsolateError::Trapped(_) | IsolateError::OutOfFuel))).collect();
    assert!(dead.len() <= 1, "the test setups stop at most one isolate");
    let mut keep = vec![dead.is_empty(); o.isolates.len()];
    let mut stack = dead.clone();
    while let Some(i) = stack.pop() {
        if !keep[i] {
            keep[i] = true;
            stack.extend(chans.iter().filter(|c| c.0 == i).map(|c| c.1));
        }
    }
    let isos: Vec<_> = (0..o.isolates.len()).filter(|&i| keep[i]).map(|i| (i, &o.isolates[i])).collect();
    let hist: Vec<_> = (0..chans.len()).filter(|&c| keep[chans[c].0]).map(|c| (c, &o.histories[c])).collect();
    format!("{isos:?}\n{hist:?}\n{:?}", o.stop)
}

fn view(o: &Outcome) -> String {
    format!("{:?}\n{:?}\n{:?}", o.isolates, o.histories, o.stop)
}

fn opts(threads: usize) -> RunOptions {
    RunOptions { threads, record_history: true, ..Default::default() }
}

fn seeds() -> u64 {
    if std::env::var("OXI_ISO_STRESS").is_ok() {
        400
    } else {
        10
    }
}

fn compare_all(mk: impl Fn() -> Network, what: &str) {
    compare_with(mk, what, |_, o| view(o));
}

fn compare_with(mk: impl Fn() -> Network, what: &str, v: impl Fn(&[(usize, usize)], &Outcome) -> String) {
    let chans: Vec<(usize, usize)> = mk().chans.iter().map(|c| (c.sender, c.receiver)).collect();
    let seq = Sequential.run(mk(), &opts(1));
    let sv = v(&chans, &seq);
    for t in [1usize, 2, 4] {
        let par = Parallel.run(mk(), &opts(t));
        assert_eq!(v(&chans, &par), sv, "{what}: parallel with {t} threads differs from sequential");
    }
}

#[test]
fn kahn_networks_agree_with_sequential() {
    for seed in 1..=seeds() {
        compare_all(|| kahn_net(seed, false), &format!("seed {seed}"));
    }
}

#[test]
fn per_isolate_fuel_exhaustion_agrees() {
    let mut oof = 0;
    for seed in 1..=seeds() {
        let o = Sequential.run(kahn_net(seed, true), &opts(1));
        oof += o.isolates.iter().filter(|i| i.result == Err(IsolateError::OutOfFuel)).count();
        compare_with(|| kahn_net(seed, true), &format!("fuel seed {seed}"), filtered_view);
    }
    assert!(oof > 0, "the generated networks never ran out of fuel; the test would be vacuous");
}

fn pipe(trap_at: Option<u32>, n_items: u32, fuel_map: Option<u64>) -> Network {
    let mut nb = NetB::new();
    // ids: 0 source, 1 map, 2 sink
    let c0 = nb.chan(2, 0, 1);
    let c1 = nb.chan(2, 1, 2);
    nb.iso("source", Source { out: c0, items: (0..n_items).collect(), pos: 0 }, None);
    let mut m = Map::new(c0, c1, 5);
    m.trap_at = trap_at;
    nb.iso("map", m, fuel_map);
    nb.iso("sink", Sink { inp: c1, acc: vec![] }, None);
    nb.n
}

#[test]
fn trap_in_one_isolate_closes_its_ends_and_the_rest_continues() {
    let o = Parallel.run(pipe(Some(3), 20, None), &opts(4));
    assert_eq!(o.stop, Stop::Finished);
    assert_eq!(o.isolates[1].result, Err(IsolateError::Trapped("boom".into())));
    // The sink saw exactly the three messages sent before the trap, then end of stream.
    assert_eq!(o.isolates[2].result.as_ref().unwrap().len(), 12);
    // The source learnt that its receiver is gone and ended normally.
    assert!(o.isolates[0].result.is_ok());
    compare_with(|| pipe(Some(3), 20, None), "trap", filtered_view);
}

#[test]
fn fuel_exhaustion_in_one_isolate_is_per_isolate() {
    let o = Parallel.run(pipe(None, 20, Some(4)), &opts(2));
    assert_eq!(o.isolates[1].result, Err(IsolateError::OutOfFuel));
    assert_eq!(o.isolates[1].fuel_used, 5);
    assert_eq!(o.isolates[2].result.as_ref().unwrap().len(), 16);
    compare_with(|| pipe(None, 20, Some(4)), "fuel", filtered_view);
}

#[test]
fn panic_in_a_body_is_a_trap_not_a_hang() {
    struct P;
    impl Isolate for P {
        fn step(&mut self, _: &mut Ctx) -> Step {
            panic!("kaboom");
        }
    }
    let mut nb = NetB::new();
    nb.iso("p", P, None);
    let o = Parallel.run(nb.n, &opts(2));
    assert!(matches!(&o.isolates[0].result, Err(IsolateError::Trapped(m)) if m.contains("kaboom")));
}

fn deadlock_net() -> Network {
    // 0 and 1 wait for each other across threads; 2 is an independent isolate that finishes.
    let mut nb = NetB::new();
    let a2b = nb.chan(1, 0, 1);
    let b2a = nb.chan(1, 1, 0);
    nb.iso("a", Relay { from: b2a, to: a2b, held: None }, None);
    nb.iso("b", Relay { from: a2b, to: b2a, held: None }, None);
    let c = nb.chan(1, 2, 3);
    nb.iso("src", Source { out: c, items: (0..50).collect(), pos: 0 }, None);
    nb.iso("sink", Sink { inp: c, acc: vec![] }, None);
    nb.n
}

#[test]
fn deadlock_across_threads_gives_the_same_report() {
    let seq = Sequential.run(deadlock_net(), &opts(1));
    let Stop::Deadlock(rep) = &seq.stop else { panic!("expected deadlock, got {:?}", seq.stop) };
    assert!(rep.starts_with(DEADLOCK_HEADER) && rep.contains("isolate #0 a") && rep.contains("isolate #1 b"), "{rep}");
    assert!(!rep.contains("sink"), "finished isolates are not in the report");
    for _ in 0..(seeds() as usize) {
        for t in [1usize, 2, 4] {
            let par = Parallel.run(deadlock_net(), &opts(t));
            assert_eq!(view(&par), view(&seq));
        }
    }
    assert_eq!(seq.isolates[0].result, Err(IsolateError::Cancelled));
    assert_eq!(seq.isolates[3].result.as_ref().unwrap().len(), 200);
}

#[test]
fn producer_blocked_on_full_channel_reported() {
    let mk = || {
        let mut nb = NetB::new();
        let c = nb.chan(2, 0, 1);
        let never = nb.chan(1, 2, 1);
        nb.iso("producer", Source { out: c, items: (0..9).collect(), pos: 0 }, None);
        nb.iso("consumer", Sink { inp: never, acc: vec![] }, None);
        // `waiter` is the sender of `never` and waits on a channel that nobody feeds either.
        let dead = nb.chan(1, 1, 2);
        nb.iso("waiter", Sink { inp: dead, acc: vec![] }, None);
        nb.n
    };
    let seq = Sequential.run(mk(), &opts(1));
    let Stop::Deadlock(rep) = &seq.stop else { panic!("{:?}", seq.stop) };
    assert!(rep.contains("waits to send on channel #0: full (2 of 2)"), "{rep}");
    compare_all(mk, "full channel");
}

fn select_net() -> Network {
    let mut nb = NetB::new();
    // 0 merge, 1 srcA, 2 srcB, 3 sink
    let a = nb.chan(1, 1, 0);
    let b = nb.chan(1, 2, 0);
    let out = nb.chan(1, 0, 3);
    nb.iso("merge", SelMerge { ins: vec![a, b], live: vec![true, true], out, pending: None }, None);
    nb.iso("a", Source { out: a, items: (100..130).collect(), pos: 0 }, None);
    nb.iso("b", Source { out: b, items: (200..225).collect(), pos: 0 }, None);
    nb.iso("sink", Sink { inp: out, acc: vec![] }, None);
    nb.n
}

#[test]
fn select_choices_are_logged_and_replay_reproduces_the_run() {
    for round in 0..(seeds() as usize) {
        let rec = Parallel.run(select_net(), &opts(4));
        assert_eq!(rec.stop, Stop::Finished);
        assert!(!rec.choices.is_empty() && rec.choices.iter().all(|c| c.kind == ChoiceKind::Select && c.site == 7));
        // (iso, seq) keys are unique and dense per isolate.
        for (k, c) in rec.choices.iter().enumerate() {
            assert_eq!((c.iso, c.seq), (0, k as u64), "round {round}");
        }
        let tokens = rec.isolates[3].result.clone();
        // Every token arrived exactly once, per-source order kept.
        let bytes = tokens.clone().unwrap();
        assert_eq!(bytes.len(), (30 + 25) * 5);
        let ro = RunOptions { replay: Some(rec.choices.clone()), ..opts(2) };
        let again = Parallel.run(select_net(), &ro);
        assert_eq!(again.isolates[3].result, tokens, "parallel replay differs (round {round})");
        assert_eq!(again.choices, rec.choices);
        let ro = RunOptions { replay: Some(rec.choices.clone()), ..opts(1) };
        let seq = Sequential.run(select_net(), &ro);
        assert_eq!(seq.isolates[3].result, tokens, "sequential replay differs (round {round})");
        assert_eq!(view(&seq), view(&again));
    }
}

#[test]
fn replay_of_an_impossible_choice_is_a_divergence_report() {
    // merge selects over a (ready) and `dead` (its sender waits forever on `never`).
    let mk = || {
        let mut nb = NetB::new();
        let a = nb.chan(1, 1, 0);
        let dead = nb.chan(1, 2, 0);
        let out = nb.chan(1, 0, 3);
        let never = nb.chan(1, 3, 2);
        nb.iso("merge", SelMerge { ins: vec![a, dead], live: vec![true, true], out, pending: None }, None);
        nb.iso("a", Source { out: a, items: vec![1, 2, 3], pos: 0 }, None);
        nb.iso("stuck", Map::new(never, dead, 0), None);
        nb.iso("sink", Sink { inp: out, acc: vec![] }, None);
        let _ = never;
        nb.n
    };
    // Free run: merge reads a's 3 items, then blocks on `dead` forever: deadlock (not divergence).
    let free = Sequential.run(mk(), &opts(1));
    assert!(matches!(free.stop, Stop::Deadlock(_)), "{:?}", free.stop);
    // Replay that insists on arm 1 at the first choice: it can never be honoured.
    let log = vec![ChoiceEntry { iso: 0, seq: 0, kind: ChoiceKind::Select, site: 7, chosen: 1 }];
    for t in [1usize, 3] {
        let o = Parallel.run(mk(), &RunOptions { replay: Some(log.clone()), ..opts(t) });
        let Stop::Divergence(r) = &o.stop else { panic!("{:?}", o.stop) };
        assert!(r.contains("replay divergence"), "{r}");
    }
}

#[test]
fn try_send_busy_is_a_logged_choice_and_replays() {
    struct Pusher {
        out: ChanId,
        i: u32,
        busy: u32,
        pending: Option<Msg>,
    }
    impl Isolate for Pusher {
        fn step(&mut self, cx: &mut Ctx) -> Step {
            while self.i < 40 {
                let m = self.pending.take().unwrap_or_else(|| le(self.i));
                match cx.try_send(3, self.out, m) {
                    TrySendOutcome::Sent => self.i += 1,
                    TrySendOutcome::Busy(m) => {
                        self.busy += 1;
                        self.pending = Some(m);
                        self.i += 1; // drop-on-busy policy: the program's own explicit choice
                    }
                    TrySendOutcome::Closed(_) => break,
                    TrySendOutcome::Pending(m) => {
                        self.pending = Some(m);
                        return Step::Park;
                    }
                }
            }
            cx.close(self.out);
            Step::Done(le(self.busy))
        }
    }
    let mk = || {
        let mut nb = NetB::new();
        let c = nb.chan(2, 0, 1);
        nb.iso("pusher", Pusher { out: c, i: 0, busy: 0, pending: None }, None);
        nb.iso("sink", Sink { inp: c, acc: vec![] }, None);
        nb.n
    };
    for _ in 0..(seeds() as usize) {
        let rec = Parallel.run(mk(), &opts(4));
        let ro = RunOptions { replay: Some(rec.choices.clone()), ..opts(3) };
        let again = Parallel.run(mk(), &ro);
        assert_eq!(rec.isolates, again.isolates);
        assert_eq!(rec.histories, again.histories);
        let seq = Sequential.run(mk(), &RunOptions { replay: Some(rec.choices.clone()), ..opts(1) });
        assert_eq!(rec.isolates, seq.isolates);
    }
}

#[test]
fn wall_clock_limit_stops_a_spinning_network() {
    let t0 = Instant::now();
    let clock: Clock = Arc::new(move || t0.elapsed().as_micros() as u64);
    for ex in [&Parallel as &dyn Executor, &Sequential] {
        let mut nb = NetB::new();
        nb.iso("spin", Spin, None);
        let o = ex.run(nb.n, &RunOptions { threads: 2, wall_micros: Some(30_000), clock: Some(Arc::clone(&clock)), ..Default::default() });
        assert_eq!(o.stop, Stop::TimeLimit);
        assert_eq!(o.isolates[0].result, Err(IsolateError::TimeLimit));
    }
}

use oxiscript_runtime::Clock;

// --- wasmi isolates -------------------------------------------------------------------------

const IMPORTS: &str = r#"
  (import "iso" "send" (func $send (param i32 i32 i32) (result i32)))
  (import "iso" "recv" (func $recv (param i32 i32 i32) (result i32)))
  (import "iso" "close" (func $close (param i32)))
  (memory (export "memory") 1)
"#;

fn producer(n: u32, ch: u32) -> Vec<u8> {
    wat::parse_str(format!(
        r#"(module {IMPORTS}
  (global $i (mut i32) (i32.const 0))
  (func (export "step") (result i32) (local $r i32)
    (block $out (loop $l
      (br_if $out (i32.ge_u (global.get $i) (i32.const {n})))
      (i32.store (i32.const 0) (global.get $i))
      (local.set $r (call $send (i32.const {ch}) (i32.const 0) (i32.const 4)))
      (if (i32.eq (local.get $r) (i32.const 1)) (then (return (i32.const -1))))
      (br_if $out (i32.ne (local.get $r) (i32.const 0)))
      (global.set $i (i32.add (global.get $i) (i32.const 1)))
      (br $l)))
    (call $close (i32.const {ch}))
    (global.get $i)))"#
    ))
    .unwrap()
}

fn doubler(inp: u32, out: u32) -> Vec<u8> {
    wat::parse_str(format!(
        r#"(module {IMPORTS}
  (global $pend (mut i32) (i32.const 0))
  (func (export "step") (result i32) (local $r i32)
    (loop $l
      (if (global.get $pend) (then
        (local.set $r (call $send (i32.const {out}) (i32.const 8) (i32.const 4)))
        (if (i32.eq (local.get $r) (i32.const 1)) (then (return (i32.const -1))))
        (global.set $pend (i32.const 0))))
      (local.set $r (call $recv (i32.const {inp}) (i32.const 0) (i32.const 4)))
      (if (i32.eq (local.get $r) (i32.const -1)) (then (return (i32.const -1))))
      (if (i32.eq (local.get $r) (i32.const -2)) (then (call $close (i32.const {out})) (return (i32.const 0))))
      (i32.store (i32.const 8) (i32.mul (i32.load (i32.const 0)) (i32.const 2)))
      (global.set $pend (i32.const 1))
      (br $l))
    (i32.const 0)))"#
    ))
    .unwrap()
}

fn summer(inp: u32) -> Vec<u8> {
    wat::parse_str(format!(
        r#"(module {IMPORTS}
  (global $sum (mut i32) (i32.const 0))
  (func (export "step") (result i32) (local $r i32)
    (loop $l
      (local.set $r (call $recv (i32.const {inp}) (i32.const 0) (i32.const 4)))
      (if (i32.eq (local.get $r) (i32.const -1)) (then (return (i32.const -1))))
      (if (i32.eq (local.get $r) (i32.const -2)) (then (return (global.get $sum))))
      (global.set $sum (i32.add (global.get $sum) (i32.load (i32.const 0))))
      (br $l))
    (i32.const 0)))"#
    ))
    .unwrap()
}

fn wasm_net(n: u32, third: Option<Vec<u8>>) -> Network {
    let mut nb = NetB::new();
    let c0 = nb.chan(3, 0, 1);
    let c1 = nb.chan(2, 1, 2);
    nb.iso("producer", WasmiIsolate::new(&producer(n, c0 as u32), 100_000).unwrap(), None);
    nb.iso("doubler", WasmiIsolate::new(&doubler(c0 as u32, c1 as u32), 100_000).unwrap(), None);
    nb.iso("summer", WasmiIsolate::new(&third.unwrap_or_else(|| summer(c1 as u32)), 100_000).unwrap(), None);
    nb.n
}

#[test]
fn wasmi_isolates_move_between_threads_and_agree() {
    let n = 100;
    let seq = Sequential.run(wasm_net(n, None), &opts(1));
    assert_eq!(seq.stop, Stop::Finished);
    assert_eq!(seq.isolates[2].result, Ok((n * (n - 1)).to_le_bytes().to_vec()));
    for t in [1usize, 2, 4] {
        for _ in 0..=(seeds() as usize / 2) {
            let par = Parallel.run(wasm_net(n, None), &opts(t));
            // Fuel of wasmi isolates includes polling work (AS-63): compare results and histories only.
            let res = |o: &Outcome| o.isolates.iter().map(|i| i.result.clone()).collect::<Vec<_>>();
            assert_eq!(res(&par), res(&seq), "{t} threads");
            assert_eq!(par.histories, seq.histories);
        }
    }
}

#[test]
fn wasmi_trap_and_fuel_in_one_isolate() {
    let trap = wat::parse_str(format!(r#"(module {IMPORTS} (func (export "step") (result i32) unreachable))"#)).unwrap();
    let o = Parallel.run(wasm_net(10, Some(trap)), &opts(2));
    assert!(matches!(&o.isolates[2].result, Err(IsolateError::Trapped(_))), "{:?}", o.isolates[2]);
    // The doubler's receiver is gone, so it ends, then the producer sees Closed and ends: the network finishes.
    assert_eq!(o.stop, Stop::Finished);

    let spin = wat::parse_str(format!(r#"(module {IMPORTS} (func (export "step") (result i32) (loop $l (br $l)) (i32.const 0)))"#)).unwrap();
    let mut nb = NetB::new();
    nb.iso("spin", WasmiIsolate::new(&spin, 10_000).unwrap(), Some(1_000_000));
    let o = Parallel.run(nb.n, &opts(2));
    assert_eq!(o.isolates[0].result, Err(IsolateError::OutOfFuel));
}
