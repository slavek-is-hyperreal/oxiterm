# 8.IO slice 1: BAD ACTOR round (`host:clock@1`, `host:fs@1`)

Date: 2026-12-06. Model: Opus. Target: branch `io-slice1` at b4c969f (it includes `origin/dev`). Fixes are on branch `ba-io-slice1`. The lead merges them.

Scope: the sandbox boundary of `host:fs@1`. A program must never read, write or learn anything outside the directories the operator grants. The round also covered the `host:clock@1` claims and every route by which these capabilities could reach the playground, the wasm bundles, OxiUI page scripts or `oxi test`.

Result: 0 high, 2 medium, 5 low, 1 docs. All are fixed, and each has a regression test. The path walk itself held: `openat(O_NOFOLLOW | O_DIRECTORY)` one component at a time was not broken by any race or name tried.

## Findings

| Id | Severity | Input | Fix | Test |
|---|---|---|---|---|
| BA-IO-01 | medium | `oxi run --allow-fs=/proc:ro` (for example, to let a monitoring script read `loadavg`). The program then calls `list("")` to find the pid of `oxi`, and `read("<pid>/mem", addr, 65536)` to read the memory of `oxi` itself at any address. `<pid>/environ`, `cmdline` and `maps` are readable the same way. These are regular files of size 0, so the size check and the regular-file check let them through. Only the magic links (`self`, `fd/*`, `root`, `cwd`) were refused, because they are symlinks. `append` could write the small `/proc/<pid>/*` controls. The same applies to a procfs mount below a grant, such as a container's root file system. | `fstatfs` refuses procfs (`PROC_SUPER_MAGIC`) in three places. (1) When the grant is opened, with an operator error. (2) On EVERY directory the walk opens, so a path cannot pass through procfs to another mount below it (for example `binfmt_misc`). (3) On every file opened for I/O, which covers a single procfs file bind-mounted into a grant. Status 19. Linux and Android only. | `bad_actor.rs`: `procfs_cannot_be_granted`, `a_symlink_to_proc_inside_the_grant_is_never_followed`. `io_8io.rs`: `procfs_is_refused_and_overlapping_grants_are_reported` |
| BA-IO-02 | medium | `write_file` replacing a private (0600) file. The temporary `.oxs-tmp-*` was created 0644 (minus the umask). The new contents were written into it before `fchmod` restored 0600. During the write, any local user could open the temporary file and keep the descriptor. | The temporary file is created with `temp_mode(keep)` = the kept mode masked by 0644. It is never wider than the file it replaces. | `the_temporary_file_is_never_wider_than_the_file_it_replaces` (unit checks of the mode, and a watcher thread that looks at every `.oxs-tmp-*` during 400 replacements of 64 KiB) |
| BA-IO-03 | low | A hard link in the grant to a file outside it. `append` wrote through it. A race could also lead there even when no link existed at check time: the name is missing at `fstatat`, a link appears, then `openat(O_CREAT)` without `O_EXCL` opens it. The documentation listed `append` as an accepted risk. | `append` refuses a file with `st_nlink > 1` (status 19). `write_file` already replaces the name instead of writing into the file. `read` of a hard link remains documented. | `append_never_writes_through_a_hard_link` |
| BA-IO-04 | low | `list` of a directory with more than 100000 entries. The call reads all of them and then answers status 22, but the scan fuel (4 per entry) was only charged on success. Each refused call cost 400 fuel for about 100000 `getdents` entries, and a turn allows 8192 such calls. | A refused listing is charged for the entries it scanned (`ENTRY_FUEL * MAX_DIR_ENTRIES`). | `a_listing_over_the_entry_limit_is_still_charged_for_the_scan` |
| BA-IO-05 | low | Inode exhaustion. `write_file(name, [])`, an `append` that creates an empty file, and `mkdir` cost 0 bytes of the 256 MiB run quota. A program running many turns (`--frames`, callbacks) could create entries without bound on the operator's file system. | Each NEW entry counts `CREATE_COST` = 4 KiB against the run quota, which allows at most 65536 per run. A `write_file` that replaces, an `append` to an existing file and a `mkdir` answered "exists" get the 4 KiB back, so saving a state file every frame is not limited by it. A `mkdir` into a read-only grant is still answered `Denied` before anything is reserved. | `empty_files_and_directories_cannot_exhaust_the_inodes` (also: 65537 replacements, appends and repeated `mkdir` of one name never run out) |
| BA-IO-06 | low | `--allow-fs=all=/x --allow-fs=ro=/x/sub:ro`. The read-only grant can be written through the read-write grant, although the CHANGELOG says "writes into a read-only grant are refused". This follows the rule "inform, don't forbid", so it is reported, not refused. | `FsProvider::warnings()`. `oxi run` prints `warning: --allow-fs: the read-only grant ... lies inside the read-write grant ...` at start. It compares canonical paths; a bind mount is not seen, and abi.md 5.9 says so. | `a_read_only_grant_inside_a_read_write_grant_is_reported`, `procfs_is_refused_and_overlapping_grants_are_reported` |
| BA-IO-07 | low | An information leak. Without `NAME=`, the grant name visible to the program (`root_name`) was the last component of the CANONICAL path. `--allow-fs=data`, where `data` is a symlink to `.../private-project-x`, told the program `private-project-x`. | The default name is the last component as the operator typed it (`root` for `.` or `..`). | `the_default_name_is_what_the_operator_typed_not_where_a_symlink_leads` |
| BA-IO-08 | docs | A comment in `runcmd.rs` said "plain `oxi run` stays clockless and deterministic". Since this slice, `host:clock@1` is always provided. | The comment now separates the runtime's timer from the program-visible clock. abi.md 5.9 and fs.idl now describe the new behaviour. | (docs) |

## Attacks that held (no finding)

* **Path syntax.** `..`, `./a`, `a/.`, `a//b`, a trailing `/`, absolute paths, `//a`, NUL, backslash, the empty path where a name is needed, names over 255 bytes, paths over 4096 bytes and more than 64 components all return status 17 before any system call. Lookalikes are ordinary names created INSIDE the grant: fullwidth dots `．．`, `..` followed by a zero-width space, division slash `∕`, fraction slash, set minus, `...`, ` ..`, `%2e%2e`, `$HOME`, `~`, and RTL override.
* **Symlinks.**
  * A symlink to an outside file or directory, at any position and for every operation, is refused.
  * The program cannot read where a symlink points: there is no readlink, and `kind` reports `l`.
  * `remove` of a link to an outside directory removes the link only.
  * Symlinks to `/proc/self` and `/proc` inside the grant are refused for `mem`, `environ`, `fd/0`, `root/...` and `cwd/...`.
* **Races, with a helper thread.**
  * A directory and a symlink to outside swap under `d` while read, list, size, append, write_file, remove and mkdir run through `d/...` for at least 1.5 s (thousands of swaps). The program never read, listed, changed, created or removed anything outside.
  * The last component flips between a regular file, a symlink to the secret and a FIFO. The program never read the secret, never appended to it and never blocked.
* **Special files.**
  * A FIFO or a regular file in the middle of a path is refused at once.
  * A FIFO as the last component is never opened for I/O.
  * Links to `/dev/null` and `/dev/zero` are refused.
  * A directory is never a file, and `write_file` over a directory is refused.
* **Temporary files of `write_file`.**
  * They are created with `O_EXCL | O_NOFOLLOW` in the walked parent descriptor, so a planted symlink or file at the predicted name only makes the call fail (status 20), and nothing lands outside.
  * They are removed on every error path, and none are left after 400 replacements.
* **Handles.** Forged, negative, out-of-range and `i32::MIN` handles are denied (status 2). `root` and `root_name` with bad indexes return 25.
* **Answers and errors.** No answer or error that reaches the program carries a host path. Operator errors at start do name paths, but they go to the operator's stderr.
* **Descriptors.** No descriptor leaks on any error arm of the capability (400 rounds of 13 failing calls).
* **Offsets and lengths.** Huge offsets (`1 << 40`, `i64::MAX`, `u64::MAX`) return empty or status 23 and never panic. `len` 0 returns empty.
* **Not linked anywhere else.** In `cargo metadata`, only `oxiscript-cli` depends on `oxiscript-hostio`, and nothing depends on `oxiscript-cli`. `oxi test` laws use `Grants::none()`. The playground registers only the providers of `RunConfig::extra_providers`, which only `oxi run` fills.
* **A project that redeclares the interfaces.**
  * A project generated from the old `blink` template still declares its own `host:clock@1` with `sleep_ms`. `oxi check` says the project IDL replaces the built-in one; `oxi run` says `OXS-E0400`/`OXS-E0401`, with no panic.
  * A project IDL that redeclares `host:fs@1` with a different signature is refused at link time with `OXS-E0404`.
  * `host:delay@1` collides with nothing.
* **Clock.**
  * `monotonic` uses one `Instant` origin per process, so it never decreases across instances.
  * A `u64` travels as `i64` bits.
  * `now` saturates.
  * The claims about determinism hold: the clock IDL, abi.md 5.9 and SCHEMA all say a reading is an outside input.

## Not covered

* **A procfs, sysfs, debugfs or cgroup mount below a grant.** The procfs refusal (checked on every walked directory) is tested only through the grant itself and through symlinks: mounting needs privileges the test does not have. sysfs, debugfs and cgroupfs are not refused; abi.md 5.9 documents this. A read-write grant there can change kernel settings, as far as the operator's own rights allow.
* **Time limits while blocked in the kernel.**
  * A hung NFS or FUSE call is not interrupted.
  * Plain `oxi run` has no runtime timer at all; fuel decides where a program stops.
  * The millisecond budget for host calls (D-50) is not built.
* **Devices.** Another process can swap a device node in between `fstatat` and `openat` of the last component. The node is opened once (`O_NONBLOCK | O_NOCTTY`) and then refused. Opening some devices has side effects. A fix needs `O_PATH` and a reopen through `/proc/self/fd`, which conflicts with BA-IO-01.
* **Moved directories.** If another process moves a directory of the grant out of it while a call holds its descriptor, that call keeps using the descriptor (below it only; there is no `..`).
* **`kill -9` during `write_file`** leaves a `.oxs-tmp-*` file behind.
* **The edge of the run quota.** There, a `write_file` or `append` is refused even when it would only replace or grow a file: the 4 KiB is reserved before it is given back.
* **Hard links for `read`** (documented).
* **Bind mounts** of the same directory, for the overlap warning.
* **Platforms.** Only Linux was tested. The macOS and BSD build compiles the procfs check as a no-op.
* **Fuzzing.** The provider got no cargo-fuzz target in this round. The race tests ran 3 times locally, at least 1.5 s each; on a busy machine they keep running until the race was really reached, up to 15 s.
