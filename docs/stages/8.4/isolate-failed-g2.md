# Stage 8.4, task G2: a supervised isolate failure is a value, `Err(IsolateFailed { .. })`

Owner decision Q1 for F3. This page is written first so that G3 (servers) can build on the shape; the rest of the page (mechanism, tests, open points) is filled in as the work lands.

## The shape the program sees

```oxs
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
  isolate: string;            // the isolate's path, `0.2`
  name: string;               // its entry name, "" if none
  reason: FailureReason;
  message: string;            // first line of the engine's message ("" if none)
  report: string | null;      // path of the saved choice log of the run (Q4), null if none is configured
}
```

* `import { IsolateFailed, FailureReason } from "host:iso";` (they are IDL `record` / `enum` declarations of the `host:iso` interface; a program that does not import them never sees them).
* A program switches on `e.reason` (exhaustive) or reads the strings. `Refused` means nothing ran: `isolate`, `name`, `message` are `""` and `id` is `-1`.
* `Err(IsolateFailed)` is what `await iso.start_supervised_async(..)` yields; `?` propagates it when the caller returns `Result<_, IsolateFailed>`.
