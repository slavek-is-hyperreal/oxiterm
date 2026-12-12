# `oxi` command reference: JSON schema and exit codes

## Exit codes (every command)

| Code | Meaning |
|---|---|
| 0 | success (`check`: no errors, warnings allowed; `fmt --check`: nothing would change; `test`: all testable laws pass) |
| 1 | findings: errors reported by `check`, a syntax error in `fmt`, `fmt --check` would change a file, or `test` found a failing law (`OXS-L0001`) or check/compile error |
| 2 | usage, I/O or configuration error (missing path, unreadable or broken `oxi.toml` / `idl/*.idl`, unknown code, bad `new` arguments) |
| 3 | reserved (it once meant "not merged yet"); never reused |
| 4 | `run` only: the program started and stopped on a trap (integer overflow, bounds, division by zero, out of fuel, stack overflow, ...) |

## `oxi check [paths] [--json] [--fix] [--stdin --stdin-path P]`

`paths` are files or directories (default `.`; directories are searched for `*.oxs`, skipping hidden directories, `target` and `node_modules`). Each file is checked as an entry module together with its imports. The project root is the nearest ancestor holding `oxi.toml`; `host:` imports resolve against the built-in `host:log@1` and `host:state@1` plus `<root>/idl/*.idl` (a project IDL replaces a built-in one with the same module; two project files may not declare the same module). Relative imports (`"./util"`) and package names (`"pkg/mod"`, resolved from the root) map to `<root>/<name>.oxs`.

`--stdin` reads one source from stdin; `--stdin-path` names it (project lookup, messages, `file` in the output). `--fix` applies every `machine-applicable` fix to the files, re-checks, and repeats (at most 10 rounds), then reports what remains. Edits that overlap another accepted edit are skipped for that round. Convergence guard: a round must strictly reduce the number of syntax diagnostics (`OXS-E0001..E0099`); otherwise it is undone and `--fix` stops, so a file is never left worse than it was.

### `--json` document (schema 1)

Keys are emitted in alphabetical order; the shape is stable within schema 1 (fields may be added, never removed or retyped).

```json
{
  "schema": 1,
  "tool": "oxi",
  "version": "0.0.2",
  "ok": false,
  "fatal": null,
  "files": ["main.oxs"],
  "summary": { "errors": 1, "warnings": 0 },
  "diagnostics": [
    {
      "code": "OXS-E0005",
      "severity": "error",
      "message": "`==` does not exist in OxiScript; use `===`",
      "file": "main.oxs",
      "range": {
        "start": { "byte": 56, "line": 3, "col": 12, "utf16": 12 },
        "end":   { "byte": 58, "line": 3, "col": 14, "utf16": 14 }
      },
      "fixes": [
        {
          "title": "use `===`",
          "applicability": "machine-applicable",
          "edits": [
            { "file": "main.oxs", "new_text": "===",
              "range": { "start": { "...": 0 }, "end": { "...": 0 } } }
          ]
        }
      ]
    }
  ]
}
```

| Field | Type | Meaning |
|---|---|---|
| `schema` | integer | document schema version (1) |
| `ok` | bool | no errors and no fatal problem |
| `fatal` | string or null | set (and `diagnostics` empty) when the run could not start (exit 2): missing path, broken `oxi.toml` or IDL |
| `notes` | string[] (optional, only when non-empty) | things `oxi` skipped or replaced without it being an error: a symlink or special file named `*.oxs`/`*.idl` that was not read, a project IDL that replaces a built-in `host:` module. Also printed as `note: ...` on stderr. Additive: schema stays 1 |
| `fix` | object (optional, only with `--fix`) | `{applied, capped, reverted, round_limit}`: fixes applied; files with more syntax errors than one check lists (fixed the first ones per round); files where a round was undone because it did not reduce the syntax errors; files where the round limit stopped with fixes pending |
| `limits` | object (optional, only when some checked file asks for resources) | file (same key as `files[]`) to the request of its program: `{fuel, pump_fuel, memory, module_mib, source}` where `fuel` is a number or the string `"unlimited"`, `memory` and `module_mib` are MiB, only the keys given appear, and `source` is `"attribute"` (`@limits` on `main`) or `"oxi.toml"` (`[limits]`). `module_mib` is a compile-time size budget warned on `oxi build` (`OXS-W0432`, not written to the Wasm manifest and not emitted by `oxi check`); `fuel`/`pump_fuel`/`memory` are what the program asks a host for (`docs/oxiscript/abi.md` 3.7). Additive: schema stays 1 |
| `files` | string[] | entry files checked (verbatim paths relative to cwd with `/` separators; exact matching key for `diagnostics[].file`, `fixes[].edits[].file` and `file_targets`) |
| `summary` | object | counts of `errors` and `warnings` |
| `diagnostics[].code` | string | stable registry code; `oxi explain <code>` |
| `diagnostics[].severity` | `"error"`, `"warning"`, `"note"`, `"internal"` | derived from the code class |
| `diagnostics[].file` | string | the file the diagnostic is in (may be an imported module); verbatim path matching `files[]` |
| `diagnostics[].file_display` | string (optional, only when `file` contains terminal control, bidi or invisible format characters) | terminal-safe escaped form of `file` (`\xNN` / `\u{xxxx}`) for human display; additive, schema stays 1 |
| `range` | object | `start`/`end`, each `{byte, line, col, utf16}`: `byte` = UTF-8 offset from the start of the file, `line` 1-based, `col` 1-based in characters, `utf16` 1-based in UTF-16 code units (LSP / VS Code columns are `utf16 - 1`) |
| `fixes[].title` | string | what the fix does |
| `fixes[].applicability` | string | `machine-applicable`: apply without review (syntax-level repairs: `;`, `===`, parentheses, float suffix, `:` for a switch arm); `maybe-incorrect`: a proposal that may need a human (type-level changes, stub `switch` cases, several alternatives for one diagnostic, the ambiguous `?`, `for...in` to `for...of` because keys become values, and any `;` offered on a line with `throw`/`try`/`catch`); `advice`: text only, `edits` is empty |
| `fixes[].edits[]` | object | `{file, range, new_text}`: replace the bytes of `range` by `new_text` (an insertion has `start == end`); `file` uses the same verbatim path as `files[]` and `diagnostics[].file`; edits of one fix apply together; ranges are in the pre-edit file |

`oxi check` also compiles a program the front end accepted (a real entry: `main` or a `@host` export; not with local or inline Rust crates), so that it agrees with `oxi build` on the frame cap `OXS-E0434` (the diagnostic names the function and has the range of its declaration). `--no-codegen-checks` skips this step. A program with front-end errors is never compiled.

`--fix-only semicolons` (instead of `--fix`; not with `--json`) applies only the machine-applicable insertions of a missing `;` (`OXS-E0004`), with the same convergence guard; with `--stdin` it prints the fixed source on stdout (exit 0) and writes nothing. `OXS-E0004` fixes on a line that starts like a continuation (`(`, `[`, a backtick, an operator) or immediately before a line starting with a template literal (`` ` ``) are never machine-applicable, because inserting `;` there can change meaning.

Diagnostics are sorted by file then position and de-duplicated across entry files. Human `oxi check` output escapes `file`, `message`, source snippets and fix titles through the shared terminal sanitiser while looking up snippets by the verbatim `file` path.

## `oxi fmt [paths] [--check] [--stdin]`

Canonical formatter (`oxiscript-syntax`), no options, idempotent. A BOM, the file's line-ending style (CRLF stays CRLF) and the text of `//` / `///` comments are kept; raw control, bidi and invisible characters inside string literals and comments (`//`, `///`, `/* */`) are written as escapes. Files with syntax errors are not touched and exit 1 (`oxi check --fix` repairs the safe ones: the missing `;`, ...). Files are replaced atomically; symlinks and special files are skipped. `--check` lists files that would change (`would reformat <path>`) and writes nothing. `--stdin` formats stdin to stdout (exit 1 and nothing on stdout when it has syntax errors). Echoed file names and error messages are passed through the shared terminal sanitiser.

## `oxi explain <code>`

Prints the registry entry (title, severity, phase, message template, fix) and, for the common codes, a failing example with its fixed form. `OXS-` prefix and case are optional. Unknown code: exit 2.

## `oxi new <name> [--template blink|touch-button|sensor-dashboard|oxiui-page|rust-crate|server]`

Creates `./<name>/` (must not exist) with `main.oxs`, `oxi.toml`, `idl/*.idl` for the template's placeholder capabilities, `AGENTS.md`, `.vscode/extensions.json`, `.vscode/settings.json`. Every template passes `oxi check` and `oxi fmt --check`.

`oxi.toml`:

```toml
[package]
name = "demo"
version = "0.1.0"
edition = "2026"
needs = ["host:log@1", "host:state@1"]   # host interfaces main receives, in parameter order
target = "device"                          # optional default compilation target: device | web | server

[limits]                                   # optional: what the program asks the host for (a request, never a grant) and build size budget
fuel = 50000000                            # instructions per call, or "unlimited" (a request only)
pump_fuel = 100000000                      # instructions per pump (not with fuel = "unlimited")
memory = 64                                # MiB of linear memory
module_mib = 8                             # MiB compile-time .wasm size budget (warn-only on `oxi build` and `oxi run`, OXS-W0432)
```

`[limits]` is strict: unknown keys, a zero, negative, float, oversized (`memory`/`module_mib` > 4095) or wrongly typed value are errors (`OXS-E0430`, exit 2). `module_mib` maps to `@limits(module: N)` on single files; because `oxi check` does not emit `.wasm`, only `oxi build` and `oxi run` check the compiled size against `module_mib` and emit non-blocking `OXS-W0432`. A single file asks with `@limits(...)` on `main` instead; asking in both places is `OXS-E0431` (`check`, `run`, `build`).

`--target device|web|server` (on `check`, `build` and `run`) overrides `[package] target`; the default is `device`. A target is a build setting: the checker's diagnostics do not depend on it, `build` writes it into the module's manifest and `run` runs on a host configured for it (`docs/oxiscript/abi.md` 3.6). `check --json` has an additive field `"target"`: the target of `--target`, else the one of the files' project `oxi.toml`, else `"device"`. When the files belong to projects with different targets, `"target"` is the string `"mixed"` and an additive object `"file_targets"` maps each checked file to its target (the value never depends on file order). Schema stays 1. Unknown `oxi.toml` keys (a wrong-case `Target`, a typo) and unknown tables are ignored but reported as `note:` lines (stderr and the JSON `notes` field), never as an error; `[package]` knows `name`, `version`, `edition`, `needs`, `target`; the one other table is `[rust]`.

`[rust]` (8.N slice 2 & part 3a) is the conscious opt-in for linked Rust code: `crates = ["regex", "json", "./crates/greeter"]` names the `rust:` modules the project may import (a `rust:` prefix is accepted, names are compared exactly, letters, digits and `_ - . /` only; a malformed table is exit 2), and `inline = true` (or `"inline"` in `crates`) permits top-level `rust function` blocks. Without it every `rust:` import or `rust function` is `OXS-E0412`. Local crate paths are confined to `./` subdirectories of the project root with no `..` or escaping symlinks (`OXS-E0413`), and `rustc` build failures are reported as `OXS-E0414` mapped to `.rs` / `.oxs` lines. For a single file outside a project, `@rust("regex")` or `@rust("inline")` on `main` does the same; inside a project the attribute is ignored. `check --json` has an additive object `"rust": {"opt_in": [...], "linked": ["rust:regex"]}` next to the capability data, present only when something is opted in or linked, and `notes` carries the trust-model notice (also printed by `run` and `build`). The same object has an additive `audit` array, one entry per linked crate: `{"crate": "regex", "kind": "bundled"|"local", "uses_unsafe": "yes"|"no"|"unknown", "unsafe_in": ["memchr", ...], "method": "token walk v1: ...", "policy": "..."}` (the `unsafe` audit of 8.N, BA-8N3-06: every package of the graph that links is token-walked, `unknown` counts as `yes`). A local crate with `unsafe` (itself or in a dependency that is not one of the vetted bundled crates) is "capsule by default" ([8.Capsule](../../docs/roadmap/oxiscript.md)); until capsules exist it links only by explicit choice, `[rust] allow_unsafe_link = ["./crates/x"]` (each entry must also be in `crates` and be a local crate) or the operator flag `oxi --allow-unsafe-link ./crates/x`, with the warning `OXS-W0433`; without it `OXS-E0436` refuses the program on `check`, `run`, `build` and `test`. The bundled crates are vetted and need no choice. After a build the compiled Rust runtime may export only the expected names (`OXS-E0437`). Schema stays 1.

## `oxi run [file] [--fuel N] [--frames N] [--canvas-out FILE.png] [--allow-fs DIR[:ro]]`, `oxi build [file] [-o out.wasm]`

Both type-check the entry (default `main.oxs`) exactly like `oxi check` (errors: printed the same way, exit 1; a lowering error exits 1 too), then lower it to Wasm.

* `build` writes the module to `-o FILE` (default `<package name>.wasm` from `oxi.toml`, else `<file stem>.wasm`, relative to the current working directory — not the project root — so a repository cannot pick an output directory outside cwd) and exits 0. The package name must match `[A-Za-z0-9_-]{1,64}` when it is used for the default name (otherwise exit 2, nothing written). The output is written atomically (temp file in the same directory, then rename); a symlink, directory, FIFO or device at the output path is refused (exit 2), an existing regular file is replaced. An unwritable output exits 2.
* `run` runs `main` in `oxiscript-runtime` (wasmi) with the limits of the browser playground and these capabilities: `host:log@1` (levels 0-2 to stdout, 3 and 4 to stderr prefixed `warn:` / `error:`; at most 1000 lines / 64 KiB, with lines over 1024 bytes cut with the ASCII English suffix ` ... (line truncated at 1024 bytes)`, and dropped lines counted and reported), `host:state@1` (in memory, per run) and `host:canvas@1` (stage 8.Draw, `docs/oxiscript/abi.md` 5.8), and, native only, `host:clock@1` and `host:fs@1` (stage 8.IO, below). `--fuel N` sets the instruction budget (default 10000000; `--fuel 0` means the default, like the browser playground). Output is printed when the program stops, not live. A closed stdout/stderr (`oxi run x | head -1`) ends the output quietly with exit 0 (like common CLIs); any other write error (for example a full disk, `/dev/full`) exits 2 with `oxi run: cannot write output: ...`; it never panics. Exit 0 when `main` returns, 4 when it trapped (stderr: `oxi run: stopped: <reason> [OXS-E04xx]`; the log lines written before the trap are still printed), 2 when the program needs a host interface `oxi run` does not provide (use `build`).
* Files and time (stage 8.IO): `host:clock@1` is always provided (a program that reads it is not reproducible). `host:fs@1` is provided only for directories the operator names: `--allow-fs=DIR` (repeatable, at most 16; `DIR:ro` read-only; `NAME=DIR[:ro]` names a grant), `--fs-max-file-mib N` (default 64). A program that imports `host:fs` without a grant is not run (exit 2, `OXS-E0400`, the message names `--allow-fs`); a bad grant (missing directory, `/`, a directory on procfs, a file, two grants with one name, `--fs-max-file-mib` outside 1..4096) is exit 2 too. The grants are printed as a `note:` on stderr, and a read-only grant at or below a read-write grant as a `warning:` (it is writable through the read-write one). Details and the path rules: `docs/oxiscript/abi.md` 5.9.
* Processes and network (stage 8.IO slice 2): `host:proc@1` only for `--allow-proc=PROGRAM[,PROGRAM]` (absolute paths; `--proc-timeout=SECONDS`, `--proc-max-output-kib=KIB`, `--proc-env=NAME[,NAME]`) and `host:net@1` only for `--allow-net=HOST:PORT[,..]` (outgoing, names resolved once at start) and `--allow-listen=IP:PORT[,..]`. A program that imports one without its grant is not run (exit 2, `OXS-E0400`, the message names the flags); a bad grant (relative or missing program, a directory, not executable, a port 0, a name instead of an IP for `--allow-listen`) is exit 2 too. Grants are printed as `note:` lines and risky ones (shell or interpreter, non-loopback listener, program inside a writable `--allow-fs` grant) as `warning:` lines. Details: `docs/oxiscript/abi.md` 5.10.
* Drawing (stage 8.Draw): `--frames N` delivers N frame callbacks (`on_frame`) after `main` returns, without a clock, so the picture is deterministic; `--canvas-out FILE.png` writes the canvas as a PNG (written atomically, like `build -o`) and prints its size and pixel hash on stderr (`oxi run: wrote FILE.png (WxH, pixel hash ...)`). A program without `host:canvas` draws nothing.
* Resource requests (stage 8.Lim, D-61): the program's `@limits` / `[limits]` request is compared with the host policy of `oxi run`: the maxima are `--fuel N` (default 10000000; also the most a program may ask for), `--max-memory MIB` (default 16; the operator's memory maximum in both directions: it bounds a program's request and the memory of a program that asks for nothing; 0 is a usage error), `--max-module-mib MIB` (optional `.wasm` size cap, off by default; pass a positive integer to cap module size and fail oversized modules with `OXS-E0409`; 0 is a usage error), and the default pump budget; `--limits-mode refuse|grant-less|grant` says what happens above fuel/memory maxima (default `refuse`: nothing runs, stderr names the requested and the allowed value, `OXS-E0432`, exit 2; `grant-less` runs with the maximum and prints `warning[OXS-W0430]`; `grant` runs with the maximum). `--fuel` of 2^50 or more is treated like `unlimited`. `--fuel unlimited` switches the instruction budget off for the run and `--allow-unlimited` lets a program's own `fuel: "unlimited"` request be granted (without either, unlimited is refused); either prints a start-up `notice:` on stderr, starts a wall clock and ends a runaway program after `--time-limit SECONDS` (default 60) per call with exit 4. Time and memory limits always stay. Note: `oxi test` also accepts `--max-module-mib MIB` (off by default; 0 is exit 2).
* Note: the JSON `"version"` field always reflects `CARGO_PKG_VERSION` and advances with releases (`docs/oxiscript/VERSIONING.md`).
* `${x}` and `x.toString()` with an `f32`/`f64` give the shortest round-trip text (`0.1`, `1e21`, `NaN`, `-0`; exact rule in `docs/oxiscript/grammar.md` 1.2). Only the test-only Stub runtime traps as "unreachable" there; `oxi run` and `oxi build` use the linked runtime.

## `oxi test [paths] [--seed N] [--cases N] [--fuel N] [--json]`

Runs every `law` declaration in the target `.oxs` files (default `.`, walked the same way as `oxi check`) as a property-based test in `oxiscript-runtime` (wasmi), with no host capabilities required (`laws` are pure).

* `--seed N` sets the deterministic PRNG seed (default `20261204`); failing runs print the seed and a reproduction command.
* `--cases N` sets how many passing cases (satisfying any `when` precondition) to run per law (default `100`; `0` is exit `2`). Laws with 0 parameters run 1 case.
* `--fuel N` sets the instruction fuel limit per case evaluation (default `10000000`, matching `oxi run`; `0` is exit `2`).
* Parameter values are generated deterministically by type: integers with `MIN`/`MAX`/`0`/`-1`/`1` boundaries, `f32`/`f64` with `NaN`/`+0`/`-0`/`+Infinity`/`-Infinity`/denormals, `bool`, UTF-8 `string`s (including empty and multibyte sequences), `enum`s, `T | null`, `struct`s, discriminated `union`s, and arrays `T[]`.
* On failure (`false` or a runtime trap such as `overflow`, `bounds`, `out_of_fuel`), `oxi test` shrinks the counterexample (numbers toward `0`, strings and arrays shorter, struct/union fields recursively), prints the shrunk counterexample and reproduction command, and emits `OXS-L0001` (exit `1`). Generic laws and laws with unsupported parameter types (classes) are skipped (`"status": "skipped"`); a law parameter whose type holds a function is `OXS-E0125`. The reproduction command carries `--fuel` when it differs from the default, and shrinking keeps the kind of failure (a `false` counterexample never turns into an overflow trap). A law that ran fewer than `--cases` cases because its `when` precondition discarded the inputs (or that was not tested at all) gets the warning `OXS-L0003`; warnings do not change the exit code. Generated inputs are bounded (4096 value nodes per argument list, the encoded arguments at most 4096 bytes): a law whose smallest possible input is larger is skipped at once with `OXS-L0003`.

### `--json` document (schema 1)

```json
{
  "schema": 1,
  "tool": "oxi",
  "version": "0.0.5",
  "ok": false,
  "fatal": null,
  "seed": 20261204,
  "cases": 100,
  "fuel": 10000000,
  "files": ["main.oxs"],
  "summary": {
    "laws": 2,
    "passed": 1,
    "failed": 1,
    "skipped": 0,
    "errors": 1,
    "warnings": 0
  },
  "laws": [
    {
      "name": "positive_square",
      "file": "main.oxs",
      "status": "passed",
      "cases_run": 100,
      "cases_discarded": 0,
      "seed": 20261204,
      "shrink_steps": 0,
      "counterexample": null
    },
    {
      "name": "bad_add",
      "file": "main.oxs",
      "status": "failed",
      "cases_run": 1,
      "cases_discarded": 0,
      "seed": 20261204,
      "shrink_steps": 2,
      "reproduce": "oxi test main.oxs --seed 20261204 --cases 100",
      "counterexample": {
        "args": [{ "name": "a", "type": "i32", "value": "0" }],
        "reason": "false",
        "trap": null
      }
    }
  ],
  "diagnostics": [
    {
      "code": "OXS-L0001",
      "severity": "error",
      "message": "law `bad_add` fails for a = 0",
      "file": "main.oxs",
      "range": { "start": { "...": 0 }, "end": { "...": 0 } },
      "fixes": [{ "title": "reproduce with `oxi test main.oxs --seed 20261204 --cases 100`", "applicability": "advice", "edits": [] }]
    }
  ]
}
```

`diagnostics[]` uses the same shape as `oxi check --json` (including check/lowering errors if a file does not compile, and optional `notes` when non-empty). `fatal` is set (and exit is `2`) on missing paths, invalid `--cases`/`--fuel`, or broken `oxi.toml` / IDL files.
