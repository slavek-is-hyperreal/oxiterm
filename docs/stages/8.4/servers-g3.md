# Stage 8.4, task G3: servers (D-64), the pieces F3 left open

Owner decisions D-63 and D-64 (one supervised isolate per connection, `std/supervise`, `serve`, per-connection limits, a `server` template, `drain`; children's capabilities passed explicitly by the parent, plus moving a `Conn` into a child). The criterion for every open detail (D-63): convenient and predictable for LLMs and programmers. Code: `oxiscript-check` (`decl.rs`, `stmt.rs`), `oxiscript-lower/src/driver.rs`, `oxiscript-wasm/src/wrap.rs`, `oxiscript-runtime/src/{runtime,load}.rs` and `iso/`, `oxiscript-hostio/src/net.rs`, IDL `iso.idl` and `net.idl`, `oxiscript/std/serve.oxs`, `oxiscript-cli` (`manifest.rs`, `isorun.rs`, `newcmd.rs`, `templates/server/`). Tests: `oxiscript-cli/tests/servers_g3.rs`, `oxiscript-cli/src/isorun_tests.rs`.

The failure statuses are still `Err(status)` as in F3; the places that decode one are marked `// G2: IsolateFailed` (`std/serve.oxs` `handle`, the test programs) so the lead can switch them to the typed error of task G2 when merging.

## 1. Naming an isolate entry

* `@isolate_entry` on an exported, non-generic function of the entry module, or `oxi.toml` `[isolates] entries = ["name"]`; naming it in both is fine (the union, entry number = source order, which nobody writes: programs use `iso.entry("name")`). The attribute is `isolate_entry` because `isolate` is a frozen reserved word (`OXS-E0900`); the owner may prefer another spelling.
* `OXS-E0450` (placement and signature): exported, entry module only, not generic, not `main`, not also `@host`, no reserved export name (`oxi_*`, `cb:*`, `iso_*`). Parameters are capabilities a child can receive (`Log`, `Net`, `Tx`, `Rx`; Q5: a child gets what its parent passes explicitly, so `Fs`, `State` and the rest are an error at check time instead of `Denied` at run time) and at most one trailing `i32` (the start argument); the result is `void` or `i32`; an `async` entry returns `void`. `OXS-E0451`: a manifest name that is no exported function of the entry module (checked by the checker, so it is the same for `oxi check`, `oxi run`, `oxi build`).
* The lowering emits per entry an exported wrapper named like the function. It takes one `i32` per `needs` line (the child's capability handles, in `oxi_init` order) and the `arg`, picks the handles the entry asks for (an invalid handle for a capability the module never calls), and calls the entry; an `async` entry becomes a root task like `async main`. The module attribute `isolates` (list of names) makes the code generator export `oxi_init_child` and the toolchain append the `oxi.isolates` custom section. `Network` passes the handles and `arg` when the export has `needs + 1` parameters, and only `arg` when it has one (the hand-written modules of the tests).
* **The child must not run `main` again.** `oxi_init` calls the user's `main`, so every child of the old design ran the whole program again with denied capabilities (a server would `listen` in every connection). `oxi_init_child` has the signature of `oxi_init` and runs the runtime init and the module initialisers only; `Host::instantiate_child` uses it when it exists and falls back to `oxi_init`. The loader validates its type like `oxi_init` (`OXS-E0407`). Test: `an_isolate_entry_is_started_by_name_and_main_does_not_run_in_the_child`.
* `iso.entry(name: str) -> result<i32>` (additive `@1`): the entry number, status 22 for a name that is not an entry. A literal name that is not declared is a run-time `BadEntry` today, not a check-time error (open question 1).
* Single files have no `oxi.toml`, which is why the attribute exists besides the manifest list.

## 2. Moving a connection into a child

* `host:net`: `detach(conn) -> ticket`, `discard(ticket)`, `adopted() -> Conn`. `detach` removes the connection from the caller's table (affine: the old handle is `Denied`, test `a_connection_moves_into_a_supervised_child_that_echoes_it`), parks it in a pool shared by the root's provider and the children's views and answers a 31-bit ticket from a mix of the instance seed, the owner's number and a counter (single use, never 0, never one that is parked). Refused with status 20 while a `recv_async` or `write_async` of the connection is in flight, or when 64 connections are parked; a bad handle is `Denied`. The connection's `last` buffer is cleared, its `outgoing` flag is kept. A capability that drops closes its own parked tickets; `discard` closes one (only by the instance that parked it).
* `CapabilityProvider::claim_moved(ticket) -> Option<provider>` (default `None`; `NetProvider` implements it): what the network calls, when it admits a child that was started with a ticket, on the providers of the **root** isolate. The returned provider replaces the entry's own `host:net` provider for that child and holds exactly the moved connection: no connect or listen grant (`connect_count` and `listen_count` are 0), shared `conns_made` and `bytes_moved` counters of the run. The child reads its handle once with `adopted()` (the second call and a capability that was given nothing: `Denied`).
* `iso.start_conn_supervised(entry, ticket)` (async, like `start_supervised`, no channel): the ticket travels in `SpawnReq::moved`, not in `arg`, so an ordinary start argument can never name a connection. A ticket that is not parked (made up, already taken, discarded) fails the start with 16 and the child never runs; an unknown entry is 22 before anything is touched; a refused start (21, 22) leaves the connection with the caller, who closes it (`std/serve` calls `discard`).
* Test `tickets_are_single_use_unguessable_and_discard_closes_the_connection` (made-up ticket 16, second detach 2, second discard 2, a discarded ticket 16, the client sees the connection closed) and the echo test under `det` and `par:2`.

## 3. `[limits.connection]`

`oxi.toml`: `[limits.connection]` with `fuel` (instructions per guest call), `memory` (MiB) and `time_ms`, strict like `[limits]` (`OXS-E0430`; never `"unlimited"`). It applies to every child isolate of the program (the isolates started from entries; the root is not a connection).

* Fuel and memory: the child's `Limits` are the requested values lowered to the operator's own (`--fuel`, `--max-memory`); a child never gets more than the operator allows. With the table present children are built with `ignore_limit_requests`, i.e. the program's own `@limits` / `[limits]` request is not applied to them (a server that asked for 64 MiB for itself must not give every connection 64 MiB); without it children run as before.
* Time: `time_ms` is both the wall-clock limit of one call (`call_wall_micros`, the host gets a clock) and a limit on the total time the child spends inside its turns (`NetworkConfig::child_run_limit`, checked at the start of a turn); both stop the child with `TimeLimit` (19), which a supervised parent is told. Waiting for the network is not running (D-63).
* Tests: `connection_limits_cap_a_child_and_the_parent_goes_on`, `a_connection_time_limit_stops_a_child_that_computes_for_ever`, `connection_limits_are_validated`, unit test `connection_limits_can_only_lower_what_the_operator_allows`. Memory is only covered by the unit test of the mapping.

## 4. `std/serve`

`serve(net, iso, timer, clock, listener, entry, policy, options, server): Result<i32, i32>`, `ServeOptions`, `defaultOptions()`, `Server` (see `docs/oxiscript/std.md`). What a reader of the code should know:

* **A fixed pool of handler tasks.** `Task` handles are affine and cannot be stored, so a loop cannot spawn a growing number of tasks (`s.spawn(...)` as a statement is `OXS-E0802`). `serve` runs one acceptor task, `options.maxConnections` (at most 60) handler tasks and an overseer, nested by recursion (`pool`), each level `cancel`s its handler on the way out. Consequences: at most that many isolates alive; more connections wait in a queue of that size and then in the OS backlog (no connection is dropped for load); idle handlers poll the queue with a back-off (2 ms doubling to 40 ms plus 3 ms per handler, so they do not wake together): an idle server is a few hundred cheap wake-ups a second (about 5 % of one core in a debug build with 16 handlers; not measured in release), and the first connection after a long idle waits at most the handler's cap (40 to 90 ms) before it is picked up.
* **Failure policy.** `restart(n, ms)` cannot restart a connection (its socket is closed with the child), so it means "keep serving, count against the budget", `escalate()` stops accepting at the first failure and `serve` returns `Err(status)`, `ignore()` never stops. The window uses `clock.now()`, hence the `Clock` argument. A start refused with 21 is counted in `server.rejected`, it is not a failure.
* **`drain`.** `server.drain()` (any task holding the `Server`) or `options.stopAfter`: the acceptor stops, the overseer closes the listener and waits for queued and live connections for `drainMs` (10 ms steps); leaving the scope cancels what is left, the child isolate stops with `Cancelled` (test `drain_stops_accepting_and_cancels_what_outlives_the_deadline`: a silent client is cancelled at the deadline, not after the child's own 20 s timeout).
* Tests: `serve_runs_one_isolate_per_connection_and_a_bad_client_stops_only_its_own` (six concurrent clients, three trap, under `det` and `par:3`; the counters show three `trapped` isolates), `serve_escalate_stops_at_the_first_failure_and_restart_has_a_budget`, the drain test, a bad entry name (22).

## 5. `oxi new --template server`

`main.oxs` (an HTTP-ish server: answers `GET /path`, 400 for garbage, `/crash` traps its own isolate to show supervision) and `oxi.toml` (`needs`, `[isolates]`, `[limits.connection]`). It passes `oxi check` and `oxi fmt --check`; the template is not in the `every_template_creates_checks_formats_and_declares_its_needs` loop of `cli.rs` because that test parses a non-`async` `main`. Test `the_server_template_checks_formats_and_answers_http_requests_on_localhost` runs it on an ephemeral port, sends plain, malformed, crashing and eight concurrent requests and checks the answers and that the server is still up. Note for authors of templates: `oxi fmt` rewrites `\n` escapes inside template literals into raw line breaks (`\r` becomes a raw carriage return in the source); the template builds its response with `+` and plain strings for that reason.

## 6. Not done

* Per-connection replay (`--replay LOG --isolate <path>`) and per-isolate choice logs: the choice log is still per network. Per-isolate counters are in the report since F3.
* `Fs`, `State` and the other capabilities cannot be given to a child (`OXS-E0450`); passing them explicitly (the Q5 rule beyond `Net`) needs the same ticket mechanism per capability.
* A check-time error for a literal `iso.entry("name")` that is not an entry.
* Memory limit of a connection isolate is not tested end to end; native (`oxi-native`) has no isolates, `oxi_init_child` is ignored there.

## 7. Open questions for the owner

1. Should `iso.entry("typo")` with a literal be a check error? It is cheap, but a name can also be computed.
2. The attribute is spelled `@isolate_entry` because `isolate` is reserved. Is that the name you want, or `@entry`?
3. `[limits.connection]` applies to every child isolate. Is a table per entry (`[limits.connection.handleConnection]`) wanted once a program has several kinds of child?
4. Idle polling of the handler pool is the price of not being able to store tasks. A host-level "wait for any child" operation or a task list in the language would remove it.

## 8. Risky spots for the BAD ACTOR round

* `Network::build_runtime` / `admit`: the claim of `moved` on the root's providers; a claim that fails becomes a start failure (`Error::BadCall`, status 16) after the ticket was already taken (the connection is dropped, i.e. closed, with the provider).
* `NetProvider::claim_moved`, `Pool`, `NetCap::detach` / `discard` / drop: tickets of a capability that dies, the pool lock order (pool lock, then the table), `busy()` before `detach`.
* `Instance::build(.., child)`: `oxi_init_child` selection; `load.rs` validation; the `oxi.isolates` section is appended after compilation (`append_custom_section`), not by the code generator.
* The entry wrapper (`build_isolate_entries`): capability handle for an interface the module never calls (invalid handle 0), async entry result ignored.
* `child_limits` (`isorun.rs`): `ignore_limit_requests` for children, `call_wall_micros` needs the clock (`no_clock = false`).
* The checker records `[isolates]` names like the attribute (`check_isolate_entry_placement`): a manifest name of a non-function is `OXS-E0451`, one that is a non-exported function too.
* `CheckOptions::isolates` and `lower::Options::isolates` are new fields (all `CheckOptions { .. }` literals of the repository were updated; tests use `..Default`).
