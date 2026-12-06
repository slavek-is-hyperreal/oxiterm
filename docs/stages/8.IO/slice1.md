# 8.IO Files, processes and network for programs: slice 1 (clock and files)

Status: slice 1 done on branch `io-slice1` (not merged by the author). Scope of the slice: `host:clock@1` and `host:fs@1` for `oxi run`. Reference: `docs/oxiscript/abi.md` 5.9, `oxiscript/oxiscript-abi/idl/clock.idl`, `fs.idl`.

## What is in it

* **`host:clock@1`**: `now()` wall-clock milliseconds (`i64`), `monotonic()` nanoseconds (`u64`). Always provided by `oxi run`. Reading it makes a run non-reproducible (documented in the IDL and abi.md); laws (`oxi test`) are instantiated with no grants at all.
* **`host:fs@1`**: directory handles from the operator's `--allow-fs=[NAME=]DIR[:ro]` (repeatable, at most 16), `--fs-max-file-mib`. Ranged reads (bytes and UTF-8 text), atomic `write_file`, `append`, `kind`, `size`, `exists`, sorted paged `list`, `mkdir`, `remove` (file, symlink, empty directory).
* **Where the code lives**: new crate `oxiscript/oxiscript-hostio` (deps: `oxiscript-abi`, `oxiscript-runtime`, `rustix` for `openat` and friends, already in the tree, Apache-2.0 / MIT). `RunConfig::extra_providers` in `oxiscript-playground` is how a native embedder passes providers; only `oxi run` fills it. Registering a provider is the only way a capability is granted, so the playground (no providers, no way to add one from a page), the wasm bundles and OxiUI page scripts (a separate host) cannot have them.
* **Grants** are the operator's alone: command-line flags, never `oxi.toml`. `needs` in the manifest only declares the request (without it `oxi check` says `OXS-E0400`). A program that imports `host:fs` and is run without `--allow-fs` is rejected at run time with `OXS-E0400` and a message that names the flag. No new reason code was needed.
* The `blink` template's placeholder `host:clock@1` (with `sleep_ms`) became `host:delay@1`: the name now belongs to the real clock.

## Path resolution (the security-relevant part)

1. The text is checked before any system call: relative only, no `.`, `..`, empty component, NUL, backslash; at most 4096 bytes, 255 per name, 64 components.
2. The grant is a directory descriptor opened at start (symlinks in the operator's own path are followed once; `/` refused). Every component is opened with `openat(parent_fd, name, O_NOFOLLOW | O_DIRECTORY)`; the string path is never given to the OS, so there is no check-then-use gap: a symlink swapped in between two calls is refused by the kernel when it is met (tests swap one in).
3. The last component: `fstatat(AT_SYMLINK_NOFOLLOW)`, open with `O_NOFOLLOW | O_NONBLOCK | O_NOCTTY`, `fstat`, must be a regular file with the same device and inode. Devices, FIFOs and sockets are never opened for I/O.
4. The interface cannot create symlinks, hard links or renames. `write_file` writes a temporary file next to the target and renames it, so a hard link already in the grant is replaced, not written through.

## Tests

`oxiscript/oxiscript-hostio/tests/sandbox.rs` (escape attempts: `..`, absolute, NUL, long names and depth, symlinks to outside files and directories used for every operation, a symlink swapped in after a successful call, a hard link, FIFO, `/dev/null` links, read-only grant, size limit, listing order and paging, descriptor leak), `tests/provider.rs` (forged handles, per-turn budget, write quota, statuses), `tests/not_linked.rs` (only `oxi` depends on the crate), `oxiscript/oxiscript-cli/tests/io_8io.rs` (real programs through the `oxi` binary: round trip, escapes with real statuses, read-only, ungranted run and `needs`, clock, flood, playground compile and run-time refusal), `oxiterm-core/tests/io_not_granted.rs` (page scripts with every spelling of `caps`).

## Not done in this slice

* `host:proc@1` (spawn allowed commands) and `host:net@1` (listen, HTTP server helper), and the App Server for the counter demo (the stage gate): later slices.
* `host:datastream` (D-58): not implemented. The design is compatible (separate interface, operator-configured named sources, no paths); nothing here constrains it.
* The millisecond budget for host calls and I/O (D-50 follow-up, 8.Lim): calls are charged fuel (flat + bytes + entries) and limited per turn, but not measured in wall-clock milliseconds.
* A time limit does not interrupt a call blocked inside the kernel (a hung NFS or FUSE mount); it is checked between host calls.
* Known residue, the operator's side: a hard link inside a grant to a file outside it, and a mount point below a grant. Only Unix (`--allow-fs` is refused elsewhere).
* Subdirectory handles, rename, symlink creation, file locking, permissions and timestamps, recursive remove, a whole-file read helper in `std` (a program loops over ranged reads).
* The BAD ACTOR round: [bad-actor-slice1.md](bad-actor-slice1.md) (2026-12-06; 2 medium, 5 low, 1 docs, all fixed on branch `ba-io-slice1`).
