# BAD ACTOR round: the async / isolates wave (8.4 "Async i izolaty" + 8.2b "Paliwo natywne i ramki" follow-ups)

One adversarial round (Opus) over the whole wave before it goes to `dev`: A1..A4, F2 (await trampoline, block
`defer`, playground drain, `op_cancel` after `await`), F3/G2 (typed `IsolateFailed`, `errrec.rs`), G3 (isolate
entries, moving a `Conn` by ticket, `[limits.connection]`, `std/serve`, record pruning, `run_us`), 8.2b F1/G1
(`localalloc.rs`, frame cap `OXS-E0434`, `oxi check` runs the frame check). Branch `wave-merge`.

Severity: **P1** escape, memory corruption reachable from a plain program, capability forgery; **P2** a limit
bypass, a wrong result, a guarantee broken in a corner; **P3** hardening, a design note, a residue.

## Findings

| Id | Sev | Where | What | Status |
|---|---|---|---|---|
| BA-W-01 | P2 | `oxiscript-runtime/src/handle.rs` | A handle table could issue the value `0` (31-bit XOR mask equal to the encoding of one slot/generation) and `decode(0)` accepted it. 0 is the value of an uninitialised slot and of the G3 entry wrapper's "interface never called" sentinel: a live capability could be named by 0. | fixed `461e1f6` |
| BA-W-02a | P1 | `oxiscript-lower/src/expr.rs` `index_expr` / `borrow_obj` / `flush_pending` | Use-after-free: a member read inside a *simple* index (`make().xs[arr.length - 1]`) ran `flush_pending`, which released **every** pending chain base, including the owned `make()` result of the outer chain, before the outer `array.get`. Release runtime: bounds trap on freed memory; debug runtime: same. | fixed `461e1f6` |
| BA-W-02b | P1 | `oxiscript-lower/src/derive.rs` `emit_eq_val` / `emit_hash_val` | Use-after-free: derived `equals`/`hash` passed unretained `array.get` / `get_field` loads into a user `equals`/`hash` (and into nested derived helpers and array loops). A user method that drops the container (pops itself off the shared array, also through an `Evil[][]` field) freed the value in use. Debug runtime: `MemoryOutOfBounds`. | fixed `461e1f6`, narrowed `9da1edd` |
| BA-W-03 | P2 | `oxiscript-runtime/src/iso/network.rs` `admit` | A `start_conn_supervised` with a ticket that was not parked ended as `reason: Trapped` (16) though nothing of the child ran; G2's rule is "`Refused` (24) = nothing ran". | fixed `461e1f6` |
| BA-W-04 | P2 | `iso/network.rs` `turn`, `oxiscript-playground/src/run.rs` `RunClock` | Run-time limit bypass: a turn under 100 000 fuel counted as *waiting* (D-63) however often it happened. A program that splits its work into short turns (1 ms sleeps; or two isolates bouncing a channel item with no wait at all) was never stopped by `--time-limit` / `[limits.connection] time_ms`; only `--wall-limit` (off by default) ended it. Measured: a root with `--time-limit 1` ran until `--wall-limit 10`, ~1 s of turns. | fixed `9da1edd`, tests reworked in the third commit |
| BA-W-05 | P3 | `iso/network.rs` `admit` (`root_providers`) | A moved ticket is claimed from the ROOT's `host:net` providers whatever isolate asked. Today only the root can hold `host:iso` (children are refused `iso` by `OXS-E0450`, and a hand-written child module gets a denied provider), so no child can redeem a ticket. If children ever get `iso`, a child could redeem its parent's or a sibling's parked ticket. | note |
| BA-W-06 | P3 | `iso/network.rs` | Known residue of G3/H1 decision 6: `Network::slots` (one `Arc<Slot>` per isolate ever admitted, scanned every round) and `limit_hit` grow with the number of isolates ever started; a long-running server slows down linearly and keeps a few hundred bytes per served connection. | open (needs its own change) |
| BA-W-07 | P3 | `oxiscript-lower/src/expr.rs` `index_expr` | `index_expr` returns early when the index lowers to no value (`idx.v == None`, only after an error was already reported) without flushing the chain bases its `borrow_obj` pushed; with mark-scoped flushing they are no longer swept by an unrelated later flush. Only reachable in a compilation that already failed. | note |

## Details

### BA-W-01 handle 0

`encode(index, gen) = ((gen << 16) | (index + 1)) ^ mask` with a 31-bit `mask` derived from the instance seed.
For a given slot exactly one generation encodes to 0. Lead decision: keep the full mask; `insert` bumps the slot's
generation when the encoding would be 0 (a generation nobody ever held, so no stale handle can match it); `decode`
rejects 0 first. `docs/oxiscript/abi.md` now says handle 0 is reserved. Checked the other allocators the claim
covers: every host capability and resource table (`host:fs`, `host:proc`, `host:net` connections and listeners,
timer, state, iso channels and operations, async ops, native host) uses this `HandleTable`; `oxi-bindgen`'s own
table issues generations `1..=0x7FFF` (never 0); `host:net` tickets skip 0.
Test: `handle::tests::handle_zero_is_never_issued_nor_accepted` (test-only constructor with the colliding mask,
generation wrap through the colliding value, opacity). Fails without the fix (`left: 0`).

### BA-W-02a chain base released by an inner chain

`borrow_obj` keeps the owned base of a field chain alive in `pending_release` until the caller has used the borrowed
value; `flush_pending` took the whole vector. `index_expr` borrows its object only when the index `is_simple`
(literals, identifiers, members, unary, binary), but a member in the index (`arr.length`, `o.p.q`, `arr[0]`) is
lowered through its own `borrow_obj` + `flush_pending`, which released the outer chain's base too. Fix:
`flush_pending(mark)` releases only the bases pushed since the matching `borrow_obj` (mark = `pending_release.len()`
taken just before it). Nothing but the index's own chains runs between the outer `borrow_obj` and `array.get` (no
calls: `is_simple` admits no call; OxiScript has no getters, grammar 6), so the outer base is alive until its flush.
The spec reviewer's alternative (drop `Member` from `is_simple`, one retain/release more per such index) is not
needed with the scoped flush; `member()`'s `drop_o` releases only its own operand.
Tests (`oxiscript-lower/tests/bad_actor_wave.rs`, release and debug runtime, live objects 0):
`ba_w02a_index_member_does_not_release_outer_owned_base`, `ba_w02a_reviewer_repro`, `ba_w02a_variants` (struct value
bases, method-call bases, three-level chains, nested indices, `byteLength` in the index),
`ba_w02a_reviewer_shapes_with_temporaries_in_the_index` (`make().xs[(s + t).byteLength - 1]`, `make().xs[other.idx]`,
`o.xs[mkArr().length - 2]`, `o.xs[make().idx]`: an index that counts as simple and creates and releases its own
temporaries). The first two fail without the fix; all pass with the scoped flush, which is why `Member` stays in
`is_simple`.

### BA-W-02b derived `equals` / `hash`

`call.rs` retains every argument of an ordinary call; the derived helpers did not. Fix: `emit_eq_val` /
`emit_hash_val` retain a managed, non-string load for the duration of its comparison / hash (covering the nested
derived helpers, the user methods and the array loops, whose array stays held across the loop) and release it on
every exit: equal, and a new `eq_rel_false` block before the shared `false` block. Only types whose comparison
can reach a user `equals` / `hash` (`may_run_user`: a class or struct with its own method, or a struct, union, array
or nullable containing one; recursive types are followed once) are retained: a derived compare of plain data stays
exactly as before. A first version retained every managed load; it fed the cycle collector's candidate buffer on
every tree comparison and failed `bad_actor_perf2b::probe_p2b_d57_every_call_at_most_opt0` (fuel of `===` on the
d57 trees), so it was narrowed.
Tests: `ba_w02b_derived_eq_retains_loads_passed_to_user_equals`, `ba_w02b_derived_hash_retains_loads_passed_to_user_hash`,
`ba_w02b_nested_array_field` (`Evil[][]`), `ba_w02b_operand_replaced_during_user_equals` and
`ba_w02b_reviewer_repro_global_reset` (the operand `G` itself replaced: the `===` caller holds its operands, so
these two pass with and without the fix; kept as regressions). The first two fail without the fix.

### BA-W-03 unparked ticket

`admit` now sets `IsolateError::Refused` (new variant, status 24 `ISO_REFUSED`) when the claim of the moved handle
fails; a failure in `build_runtime` (the child's initialiser ran) stays classified as before. Since `Refused` is the
catch-all member of `FailureReason`, the lowering pulls nothing: `id -1`, empty strings, `report: null`, exactly the
record `std/serve` builds for its own refusals. **Changed existing test** (lead decision, item 3 of the brief):
`servers_g3.rs::tickets_are_single_use_unguessable_and_discard_closes_the_connection` expects `24` instead of `16`
for the made-up and the discarded ticket. `iso.idl`, `abi.md` and `servers-g3.md` (open point 7 closed) follow.

### BA-W-04 short turns escape the run-time limit

New rule (network and single-run loop alike): short turns are waiting while their time together is at most a tenth
of the wall time (`IDLE_SHARE_DIV = 10`; per network for `--time-limit`, per isolate since its admission for
`[limits.connection] time_ms`); the part above that share counts as running. A polling server (`std/serve` wakes
every 10..100 ms) stays far below the share and is not stopped (`an_idle_server_does_not_use_up_the_run_time_limit`
still passes); a program that spends more than 10 % of the time in short turns now pays for it. A first attempt
(count short turns once their fuel together passed 100 000) stopped the idle server of that test within 25 s on a
debug build, i.e. it counted polling as running: rejected.
Tests: `oxiscript-cli/tests/bad_actor_wave.rs::ba_w04_two_isolates_bouncing_an_item_hit_the_run_time_limit` (two
children bounce one item over two channels, a few thousand fuel per turn, never waiting: the short-turn share is close
to 100 % on any machine, so the test does not depend on speed; `det` and `par:2`; with the old behaviour, checked by
setting the share to 100 %, it runs to the 60 s wall limit and fails); unit tests `idle_share_tests` (network) and
`run_clock_tests::short_turns_above_a_tenth_of_the_time_are_running` (single-run loop). A first version of the CLI
test used a timer loop (short compute + 1 ms sleep); its share depended on the machine's speed (about 15 % to 25 % on
a debug build here, below 10 % on a fast one), so it was replaced.
Residue: by design a program may still use up to a tenth of the time in short turns for free: on a fast machine a
loop of turns just under 100 000 fuel with a 1 ms sleep between them can stay under the share and run until
`--wall-limit` (it then gets about 10 % of one core). For `time_ms` the share is per isolate; for `--time-limit` it is
one tenth of the network's wall time in all.
**Owner decision**: the share (10 %) is a new number next to D-63's 100 000-fuel threshold. It is a policy
constant; a smaller share makes polling servers pay sooner, a bigger one lets more split work run free.

## Attacked without a finding

* F2 open point 6: a labelled `break` out of two nested loop blocks that both `defer` (inner defer first, then the
  outer one, once each; `continue outer` too; managed captures; live 0 on the release and the debug runtime):
  `f2_labelled_break_out_of_two_blocks_with_defers`. (`async_f2_defer.rs::a_labelled_break_runs_the_defers_of_every_block_it_leaves`
  already covered the plain case; the F2 doc's "not covered" is stale.)
* The G3 entry wrapper's handle 0 for an interface the module never calls: with BA-W-01 it can no longer
  coincide with a live handle.
* Children and `host:iso`: refused by the checker (`OXS-E0450`); tickets: 31 bits, never 0, single-use.

* Local reuse (8.2b F1) on real programs: `oxiscript-lower/tests/bad_actor_wave_localalloc.rs` compiles every
  complete program of the lowering suites and the site examples (275 programs; 19 fragments that need a loader, a
  crate opt-in or outer variables are skipped) from its OxiIR module with `reuse_locals` on and off: same log, same
  trap, same live objects, never more fuel with reuse. Passes on the release and on the debug runtime
  (`OXI_RUNTIME=linked-debug`). No finding.

## Not covered in this round

* DetExecutor vs ParExecutor at 1/2/4 threads on a program mixing the new `Refused` path with pruning: covered only
  by the existing `iso_parallel` suite.
