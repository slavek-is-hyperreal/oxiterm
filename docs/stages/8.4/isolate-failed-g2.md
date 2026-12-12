# Stage 8.4, task G2: a supervised isolate failure is a value, `Err(IsolateFailed { .. })`

Owner decision Q1 for F3. This page is written first so that G3 (servers) can build on the shape; the rest of the page (mechanism, tests, open points) is filled in as the work lands.

## The shape the program sees

```text
import { Iso, IsolateFailed, FailureReason } from "host:iso";

// iso.start_supervised_async(entry, chan, end, arg): Pending<Result<i32, IsolateFailed>>
// (the other start members keep Result<i32, i32>)

enum FailureReason {          // `host:iso` exports it; the values are the host's status codes
  Trapped = 16,
  OutOfFuel = 17,
  OutOfMemory = 18,
  TimeLimit = 19,
  Cancelled = 20,
  Panic = 23,                 // reserved: a host-side panic of the isolate (today the host aborts instead)
  Refused = 24,               // the start itself was refused (too many isolates, bad entry, ...), nothing ran
}

struct IsolateFailed {
  id: i32;                    // the failure id: the child's number under its parent (path `0.N` is N)
  path: string;               // the isolate's path, `0.2` (`isolate` is a reserved word of the language)
  name: string;               // its entry name, "" if none
  reason: FailureReason;
  message: string;            // first line of the engine's message ("" if none)
  report: string | null;      // path of the saved choice log of the run (Q4), null if none is configured
}
```

* `import { IsolateFailed, FailureReason } from "host:iso";` (they are IDL `record` / `enum` declarations of the `host:iso` interface; a program that does not import them never sees them).
* A program switches on `e.reason` (exhaustive) or reads the strings. `Refused` means nothing ran: `path`, `name`, `message` are `""` and `id` is `-1`.
* `Err(IsolateFailed)` is what `await iso.start_supervised_async(..)` yields; `?` propagates it when the caller returns `Result<_, IsolateFailed>`.

## The mechanism: IDL `enum`, `record` and `result<T, Record>`

Criterion for every open detail (D-63): convenient and predictable for LLMs and programmers. The program sees an ordinary struct and an ordinary closed enum; the ABI stays the A4 one.

* **IDL** (`oxiscript-abi/src/idl.rs`, grammar in the module docs). `enum E { A = 16, B, Last }` (`i32` values; the last member is the catch-all). `record R { id: i32 = value; why: E = status; text: str = pull_fn; log: str? = other_pull; }`: every field says where the lowering takes it from: `status` (enum field), `value` (`i32` field) or an interface function `fn pull_fn(id: i32) -> result<str>` (`str` / `str?` field). `async fn f(..) -> result<T, R>;` names the record as the error. Validation: exactly one `status` field, at most one `value` field, pulls exist with that exact signature, names do not clash. Only an `async fn` can name an error record (a plain `fn` with `result<T, R>` is refused). `IdlAsync::error` carries the record name.
* **Checker** (`build_host`). An IDL enum becomes a closed `i32` enum def and a record a read-only struct def (`DefKind::Struct`, `RecordSig`); both are registered as `module#Name` like handles, so `import { IsolateFailed, FailureReason } from "host:iso"` works and the names are not ambient. The awaited member's type is `Pending<Result<T, R>>`. `HostAsync::error` carries the record name to the lowering.
* **Lowering** (`oxiscript-lower/src/errrec.rs`, hooked into `host_finish_inner`). When `status != 0`: `named = status is one of the enum's members except the last`; `reason = named ? status : last member`; `id = named ? value : -1`; each pulled field is `named ? pull(value) : ""/null` through one out-buffer loop (64 bytes, retried with the size the host reports, at most four tries; a failing pull is `""` / `null`). The record is built after the pulls (all values first, then `Alloc` + `SetField`s) and put in the `Err` variant. The pulls are made inside `host_finish_inner`, before the lowering's `op_cancel`; they are keyed by the failure id, not by the operation, so the operation being gone is not a problem and a pull is repeatable.
* **Runtime** (`iso/caps.rs`). `Done` of a failed supervised start carries `status` = the reason (16..20) and `value` = the failure id; the packing `status |= id << 8` is removed (it was the F3 workaround: the lowering used to drop `value` of an `Err`). A `FailureRecord` keeps path, name, the first line of the engine's message, the one-line report and the log path; new pulls `failure_name`, `failure_message`, `failure_log` (`Denied` when the host names no log path). `NetLimits::failure_log` is the path an embedder saves the choice log to; `oxi run` sets it (`--choice-log FILE`, else `oxi-choice.log`; not when `[runtime] choice_log = false`) and writes the file when the run ends and an isolate failed (Q4).
* **`std/supervise`** no longer has `failureOf`, `reasonName`, `StopReason` or its own `IsolateFailed` (never released, nothing used them but the F3 test): it is policy only and does not import `host:iso`, so a program that only wants `Supervisor` need not list `host:iso` in `needs`. The failure is the `host:iso` value.

## Decisions taken (and why)

1. **The ABI is unchanged; the type the program sees changes.** `start_supervised_async` was `Result<i32, i32>` (unreleased, F3 on the wave branch), now `Result<i32, IsolateFailed>`. The `start_supervised_begin` import and the completion are the same; `value` already carried the id. `start_async` / `start2_async` keep `Result<i32, i32>` (their `Err` is a call status, nothing to say besides it; Q1 is about supervised failures). No second member name was needed because nothing compiled the old type in a release.
2. **A begin that fails is `Refused`, not a stop.** The start of a supervised child can fail before anything runs (status 21 Limit, 22 BadEntry, or `Denied`): the record has `reason = Refused`, empty strings, `id = -1`, `report = null`. A program that wants the numeric status can compare nothing: it is not exposed (the three causes are all "could not start"). If a program needs to tell Limit from BadEntry later, a `status: i32` field with `source = status` is a one-line addition to the record.
3. **`Panic` is reserved.** A panic in a capability aborts the process in wasmi's host-call boundary (F3 section 3), so no isolate can end with it today. The enum member exists so that programs written now keep compiling when a host starts to catch it.
4. **Pull per field**, not a packed blob: it reuses `out_buffer_call`'s protocol and needs no new decoder in the IR. A failure costs up to four host calls; failures are rare.
5. **Q2 (a root failure is an ordinary program stop) and Q5 (children's capabilities are passed explicitly by the parent) are not part of this task.** Q2 is already what F3 does for the root (`OXS-E0889` names "the root isolate"); Q5 belongs to the spawn design of G3.

## Tests

* `oxiscript-abi` (`idl.rs`): record / enum / error parsing, the bundled `iso.idl` record, every refusal of a bad record.
* `oxiscript-check/tests/async_f3.rs`: a program reads and switches on the failure (exhaustive switch), the plain starts keep `i32`, `?` between the two error types is `OXS-E0104` both ways, the record names are imports (not ambient), a non-exhaustive switch and a write to a field are refused. The old test that did `await iso.start_supervised_async(..)?` into `Result<_, i32>` now matches on the result (its error type changed on purpose).
* `oxiscript-runtime/tests/iso.rs`, `iso_parallel.rs`: exact `status` (the reason alone) and `value` (the id) under Det (round robin and 24 shuffled orders) and Par 1/2/4; every pull (path, name, message, log) is repeatable, an unknown id is `Denied`, `failure_log` is `Denied` until `NetLimits::failure_log` is set. The two assertions that expected `reason + 256 * id` changed: they now assert `status` and `value` separately (stronger, not weaker).
* `oxiscript-lower/tests/errrec_g2.rs`: the lowered record against a scripted `host:iso`: failure with pulls (message longer than the first 64-byte buffer, so the retry runs), success, a start the host refuses (`Refused`), an unknown failure id (all pulls `Denied`); debug and release runtime, `live objects == 0` at the end (no leak of the record, strings or `Err`).
* `oxiscript-cli/src/isorun_tests.rs`: a program **compiled from `.oxs`** (with the `oxi.isolates` section added by the test) starts a trapping child, a child that returns and a missing entry under Det, Par(1) and Par(4) and sees `trapped|0.0|boom|<message>|0|<log path>`, `ok 6` and `refused||||-1|none`, identical in all three.
* `oxiscript-cli/tests/iso_f3.rs::std_supervise_decides_and_runs`: the policy without `failureOf`.

## Risky spots for the BAD ACTOR round

* `errrec.rs`: ownership of the strings (`str_const` + `retain` on the empty branch, owned results joined through block parameters) and of the `Select` operands; the join blocks sit inside `host_finish_inner`, which `async_split` later cuts at parks (no park is emitted in them).
* The catch-all rule ("a status that is not a named member is the last member and nothing is pulled") is an IDL convention a future record must follow; `validate_records` checks only that there is exactly one `status` enum field with at least two members.
* Checker defs for IDL records use `DefKind::Struct` with `Ast::None`, `module = importing module`; anything that assumes a struct def has source (derive, `implements`, laws) must cope with one (see the object-literal probe under the open points).
* Ownership in `errrec.rs` is checked by the leak test in `errrec_g2.rs` (live == 0), not by reasoning alone.

## Open points for the owner

* A program can build an `IsolateFailed` itself with an object literal (test `a_program_can_build_a_failure_record_itself...`): useful for test doubles and for passing a failure up; the fields are read-only afterwards. Say if it should be refused.
* Should `report` be per failure instead of per run (a choice log of the run as it was at the failure)? The runtime only names the path; the file is written when the run ends, so at the time the program reads `report` the file does not exist yet.
