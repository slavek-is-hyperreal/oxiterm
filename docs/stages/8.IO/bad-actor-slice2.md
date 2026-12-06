# 8.IO slice 2: BAD ACTOR round (`host:proc@1`, `host:net@1`, the counter App Server)

Date: 2026-12-06. Model: Opus. Target: branch `io-slice2` at d6d7d0c. Fixes are on branch `ba-io-slice2`. The lead merges them.

Scope: the boundary of `host:proc@1` and `host:net@1`. The program is hostile, the operator who types the `--allow-*` flags is trusted but can make mistakes, and remote peers are hostile. The round also covered the counter App Server in OxiScript (`examples/oxs-counter-server.oxs`), the retry-loop class from abi.md 5.2, and every route by which these grants could reach the playground, OxiUI page scripts or `oxi.toml`.

**Needs the lead's sign-off: one `unsafe` block.** BA-IO2-02 cannot be fixed in safe Rust. `oxiscript-hostio` is now `#![deny(unsafe_code)]` instead of `forbid`, with one `#[allow(unsafe_code)]` function (`fdclean::set_cloexec`, an `F_SETFD` on numbers read from `/proc/self/fd`). The coordinator approved it during the round under "inform, don't forbid". The reasoning is in [slice2.md](slice2.md). A test fails if a second `unsafe` block appears in the crate.

Result: 0 P0, 0 P1, 3 P2 (01, 02, 11), 9 P3. All twelve are fixed. The residual risks listed below are separate and not numbered. Nine findings have a regression test that fails on `io-slice2` and passes on `ba-io-slice2`; this was checked by running the new tests against the old sources. Three have no test, and the table says why: 04 needs pid reuse inside a microsecond window, 07 needs thread creation to fail, and 12(a) is a timing property. Nothing escaped an allow-list. The following all held:
* the program picks programs and addresses by index;
* names are pinned at start;
* the peer is checked again after `connect`;
* the listener binds exactly the grant;
* the program file is checked again at launch.

The findings concern availability, host robustness, and claims in the documentation that were not true.

## Findings

| Id | Severity | Class | Fix | Test |
|---|---|---|---|---|
| BA-IO2-01 | P2 | **Remote stop of any server.** A server loop inside `main` is one guest turn, so the per-turn budgets (4096 calls, 16 MiB) never reset, and the per-run cap of 1024 connections counted accepted peers too. Any client that could reach the port stopped the counter server with status 20: about 800 ordinary requests, 1024 connects, or a quiet hour of idle `accept` polls. Freeing calls (`close`, `release`) were budgeted too, so a program at its budget could not free its handles. | The budgets now protect the hosts the program connects TO: `connect` and the traffic on connections it made. Calls on a listener and on accepted connections are bounded by fuel (every call, and now every byte; see BA-IO2-08), the timeouts and the 16 open connections. `close`, `close_listener`, `release` and `discard` are never refused (they are still charged fuel). Calls on unknown handles stay budgeted. | `bad_actor_slice2.rs`: `ba_io2_01_peers_cannot_use_up_a_budget_that_stops_a_server`, `ba_io2_01_closing_is_never_refused_by_the_call_budget`, `ba_io2_01_releasing_a_run_is_never_refused`. `oxiscript-cli/tests/bad_actor_io_slice2.rs`: `ba_io2_01_many_clients_cannot_stop_the_counter_server` (1100 requests, then a good one) |
| BA-IO2-02 | P2 | **Inherited descriptors reached the child.** Descriptors that `oxi` itself inherited without close-on-exec were passed on to every `host:proc` child, against the documented "no inherited descriptors". Examples: a CI runner, `exec 9<file` in a shell, a supervisor. Found by the CI gate on a GitHub runner, where the child saw two extra descriptors. Rust's own descriptors were fine. | Before every launch, every descriptor from 3 up is marked close-on-exec, from the kernel's listing of the process. When neither `/proc/self/fd` nor `/dev/fd` can be listed, `--allow-proc` is refused at start with an operator error, and a run is refused with status 18 as a fallback. This is the one `unsafe` block (see above). | `bad_actor_slice2_fds.rs`: `ba_io2_02_an_inherited_descriptor_never_reaches_the_child` (its own test binary; it clears close-on-exec on three descriptors first). `ba_io2_02_the_crate_has_exactly_one_unsafe_block` |
| BA-IO2-03 | P3 | **A cut write was reported as "nothing changed".** A `write` that sent part of its data and then timed out answered status 18. The IDL and abi.md promise that a timeout changes nothing, so a program that retried sent the first part twice, which desynchronises any protocol. | When some bytes went out, the connection is shut down and the answer is 19 (closed). Status 18 now really means that none of the failed write was sent. | `ba_io2_03_a_write_cut_part_way_closes_the_connection` (the peer counts the bytes it received) |
| BA-IO2-04 | P3 | **The group kill could hit the wrong process group.** After a normal exit, the child was reaped first and its process group killed afterwards. If the group had emptied, the kernel could already have given that id to an unrelated new group leader, which then got SIGKILL. | The exit is now seen with `waitid(WEXITED \| WNOWAIT)`, without reaping. The group is killed while the zombie still holds the id, and only then is the child reaped. After reaping, no kill is sent. | No deterministic repro: it needs pid reuse inside a microsecond window. Nothing in the wait loop can reap before the group kill, on exit or at the time limit. The existing `grandchildren_do_not_survive_the_run` and `the_time_limit_kills_the_child...` still pass with the new order. |
| BA-IO2-05 | P3 | **An escaped descendant kept a host thread forever.** A descendant that left the process group kept the output pipe open. The host's reader thread went on reading for it forever after the run, so each such run cost a thread and a buffer of up to the output cap. | The pipe threads wait with `poll` (100 ms) instead of a blocking read or write. After the run the output is marked abandoned, and the readers stop and close their ends, including on a pipe that has been silent. The escaped writer gets EPIPE. The stdin writer stops too, writing at most `PIPE_BUF` after each `POLLOUT`. | `ba_io2_05_an_escaped_descendant_loses_its_reader` (a writer that never pauses, and one that is silent first) |
| BA-IO2-06 | P3 | **A program changed in place still ran.** The launch check compared only the device and inode. A granted script appended to in place, through a read-write `--allow-fs` grant or by anyone with write access, was still run. The overlap warning existed, but the documented "the file is checked again" covered only replacement. | The size, modification time and change time are also pinned at start. Any change answers 19. | `ba_io2_06_a_program_changed_in_place_is_not_run` |
| BA-IO2-07 | P3 | **A host panic when no thread could be created.** `std::thread::spawn` panics when the system cannot create a thread (an RLIMIT_NPROC or memory limit), which would have been a host panic in the middle of a `run`. | `thread::Builder::spawn`. On failure the child's group is killed, the child is reaped, and the answer is status 18. | None (the limit cannot be set safely from a test); code review only. |
| BA-IO2-08 | P3 | **Bytes moved on `host:net` cost no fuel.** The IDL and abi.md say both the calls and the bytes moved are charged; only the calls were. | Every byte read or written costs one unit of fuel, on both kinds of connection. This is now the bound for servers (BA-IO2-01). | `ba_io2_08_bytes_moved_cost_fuel` |
| BA-IO2-09 | P3 | **Lookup answers that point inside were not reported.** A granted NAME is resolved at start by whoever runs its DNS. A name that resolves to loopback, a private or link-local network (including the cloud metadata range) or an unspecified address was accepted without a word. The start notice listed the addresses, but nothing flagged them. Literal grants that are not destinations (`0.0.0.0`) were accepted silently too. | A warning at start, following "inform, don't forbid". `localhost` and `*.localhost` are expected to be local and are not warned about. A loopback literal the operator typed is taken at its word. | `ba_io2_09_names_that_lead_inside_are_reported` |
| BA-IO2-10 | P3 | **Gaps in the warning about programs that run anything.** The warning missed three kinds of program. The dynamic loader (`ld-linux*`) runs any program it is handed. `oxi` itself lets the program grant itself every capability. Several tools that run commands or write arbitrary files had no warning (`sed`, `rsync`, `sqlite3`, `tmux`, ...). There was no warning for tools with their own network access (`curl`, `nc`), which reach past `--allow-net`, nor for set-user-ID programs. | The list was extended. `oxi` is recognised by device and inode under any name. New warnings were added for network tools and for set-user-ID and set-group-ID files. | `ba_io2_10_more_programs_that_run_anything_are_reported` |
| BA-IO2-11 | P2 | **Counter server: a slow or hostile client held or stalled it.** The server is single-threaded. Each read had a timeout, but a whole request had none, so a client that sent a byte just inside the read timeout held every other client off indefinitely. The header search rescanned the whole buffer after every read, which is quadratic in the number of reads. | A whole request now has a deadline of 5 s (`host:clock` monotonic, always provided) and at most 256 reads; otherwise the answer is 408. The header search scans only the new bytes. | `ba_io2_11_a_dripping_client_cannot_hold_the_counter_server`, `ba_io2_11_hostile_requests_never_stop_the_counter_server` (263 hostile or mutated requests: binary, cut, oversized, negative and overflowing `Content-Length`, duplicate headers, chunked, pipelined, non-UTF-8 and non-ASCII headers, overflowing numbers in JSON; a good request is served afterwards) |
| BA-IO2-12 | P3 | **Counter server: secret handling.** (a) The comparison was constant-time per byte, but it looped over the SHORTER of the two strings, so the response time revealed the length of the token. (b) A token file longer than 256 bytes was silently cut, and the first 256 bytes became the token. | (a) The loop always runs over the expected token. (b) The token file is read up to 1024 bytes; a longer one is refused at start with a message. | (a) Code review only: timing on a shared CI machine is too noisy for a test. (b) `ba_io2_12_an_overlong_token_is_refused_not_cut` |

Gate items fixed in the same branch (not security findings):
* The test helper now grants distinct files on merged-`/usr` systems and with multi-call coreutils, where `true`, `false` and `echo` are one binary. The provider still refuses the same file twice.
* `assert!(x.is_empty())` became `assert_eq!` for clippy 1.100's `assert_is_empty`.

## Residual risks (documented, not fixed in this slice)

* **A running child survives when `oxi` itself is killed** (P3). The child has its own process group, so a Ctrl-C or SIGTERM aimed at `oxi` does not reach it, and nothing enforces its time limit afterwards. The fix needs a parent-death signal set in `pre_exec` (unsafe, and run in the forked child) or a signal handler in the CLI. Both are bigger than this slice. abi.md 5.10 and proc.idl now say that the limit holds only while `oxi` lives.
* **The child shares the operator's controlling terminal** (P3). A granted program that can be told to write to a file can be told to write to the terminal directly, past `oxi`'s output sanitising. Detaching needs `setsid` in `pre_exec`. This falls under "the child is not confined"; it is documented.
* **A process-group escape by a descendant** (`setsid`, or `setpgid` into another group of the session) leaves that descendant alive. It was already listed; `setpgid` was added. Since BA-IO2-05 it no longer keeps a host thread.
* **A swap of the file between the launch check and `exec`**, by another local user with write access to the directory. Already listed. It needs `fexecve`.
* **`HandleTable` generations are 15 bits.** Since BA-IO2-01, a server can accept without a per-run cap. After about 32768 reuses of a slot, a stale connection handle the program kept could name a newer connection. This is confined to the program's own instance: a program could only confuse itself. Noted for the runtime.
* **Blocked time is not a separate budget** (D-50, 8.Lim2). A server waits in `accept` without limit as long as its fuel lasts. Unchanged.

## Attacks that held (no finding)

* **Proc allow-list.**
  * Relative paths, `PATH` names and a directory are refused. So are a file granted twice and a symlink that is swapped after the grant (the target is pinned).
  * Index escapes (`-1`, out of range, `i32::MIN`) answer 16.
  * Arguments with shell metacharacters, `$()`, backticks, newlines, leading dashes or NUL are plain text, or are refused (NUL).
  * argv[0] is the operator's name.
  * `LD_*` and `DYLD_*` reach a child only when the operator names them, and they are warned about.
  * The environment is empty otherwise.
* **Net allow-list.**
  * The program never supplies a host, address or port. A granted name is resolved once; the test resolver that would re-point it is never asked again.
  * IPv4-mapped IPv6 grants compare as IPv4.
  * Port 0 and junk grant strings are refused.
  * `--allow-listen` takes IP literals only and binds exactly that address; a non-loopback address is warned about.
  * A listen-only grant cannot connect.
  * Forged, foreign and closed handles are denied, and the two handle kinds never mix.
* **The retry-loop class (abi.md 5.2).**
  * Every host call that returns `str` or `bytes` and was added in this slice is a pure copy: `program_name`, `stdout`, `stderr`, `connect_name`, `listen_name` and `chunk`.
  * The only side effect of repeating one is the call charge. Before BA-IO2-01, a repeat exactly at the per-turn cap could be refused. Calls on server connections no longer count against that cap, and `close` is never refused.
  * `recv` checks the byte budget before it reads, so a refusal never drops bytes. There is no TOCTOU between `recv` and `chunk`: the guest is single-threaded, `chunk` reads only the stored copy of the same connection, and a reused handle number has a new generation.
* **Integers at the boundary.**
  * Negative and huge timeouts, lengths and offsets answer 16 or an empty read.
  * Sizes are at most 64 MiB, so they fit in `i32`.
  * A `local_port` is a `u16` widened.
  * No host panic was found on hostile input (fuzzed requests, forged handles, out-of-range values).
* **Counter server.**
  * Authentication is checked before the body is parsed.
  * The token is never logged.
  * Only one request is read per connection and the connection is closed afterwards, so pipelining and conflicting `Content-Length`/`Transfer-Encoding` headers cannot smuggle a second request.
  * `slice` on header lines starts after an ASCII prefix and cannot trap mid-codepoint.
  * The counters' `i64` cannot be overflowed by any realistic number of requests.
* **Grants elsewhere.**
  * Grants come only from command-line flags. `oxi.toml` cannot grant (tested), and nothing in `editors/vscode-oxiscript` builds `oxi run` grant flags.
  * The playground, OxiUI page scripts and `oxi test` do not link `oxiscript-hostio`. The crate-graph scan of slice 1 holds, and `oxiterm-core` tests try `host:proc` and `host:net`.
  * Log text from the program passes `sanitize_log`.

## Open question for the lead

* With a multi-call coreutils (one binary for `echo`, `cat`, ...: the default on the CI runner), the provider's refusal of the same file twice also refuses `--allow-proc=/bin/echo,/bin/cat`, although argv[0] makes them different tools. The refusal was kept as the coordinator decided. Granting the multi-call binary under its own name is now warned about (`coreutils` runs any applet, like `busybox`).

## Not covered

* **Kernels and platforms.**
  * Only Linux was tested.
  * On macOS and the BSDs the descriptor sweep falls back to `/dev/fd`, and `waitid(WNOWAIT)` is not built for OpenBSD.
* **Real DNS.** Resolution was tested with an injected resolver and with `localhost`, never against the network.
* **IPv6.** It was tested only on `::1`.
* **Load.** The counter server was not load-tested beyond 1100 sequential requests, and there is no cargo-fuzz target for the providers. The request fuzzing ran in-process against the real binary, with a fixed seed.
