# Stage 5.6 BAD ACTOR round (`Path` via lyon, images as textures)

Scope: `oxiterm-gpu` at commit 65628a3. Tests: `oxiterm-gpu/tests/bad_actor_56.rs` (integration, lavapipe)
and the `path::tests` unit tests. Every finding below has a test that fails (or aborts the test binary)
on the unfixed code.

## Findings

### BA-56-01 (P1) lyon's internal memory is not bounded by the output caps
- Repro: one `DisplayItem::Path` of 32 000 large cubics (`CubicTo` with control points ~9000 cells away,
  clamped at 1e5 px). `lyon` flattens each cubic at 0.025 px into its own event/edge storage before it emits
  a single vertex, so `MAX_PATH_VERTICES_PER_ITEM` never sees that memory. Measured on the unfixed
  code: 1 024 cubics 1.5 s / 227 MB, 4 096 cubics 8 s / 866 MB, 32 000 cubics: `memory allocation of
  2147483648 bytes failed` (process abort; without `ulimit` the kernel OOM-kills the GUI).
- Fix: `build_lyon_path` computes a Wang-formula upper bound of the flattened segment count
  (`PreparedPath::est_segments`); more than `MAX_FLATTENED_SEGMENTS` (16 384) is `Oversized`, rejected before
  `lyon` is called.
- Test: `ba_56_01_huge_cubics_are_rejected_before_lyon_allocates` (aborts the binary without the fix),
  unit test `ba_56_01_segment_estimate_rejects_huge_curves_and_keeps_simple_paths` (also checks that a
  quarter circle of 5000 px radius and a plain polygon stay far below the budget).

### BA-56-02 (P1) self-intersecting fills stall the frame (CPU DoS)
- Repro: a closed star polygon `{n/(n/2-1)}` (every edge crosses ~n/2 others). Unfixed: n = 1 000 took
  1.9 s, 4 000 took 8.7 s, 32 000 took 48 s for ONE item (a zigzag with 8 000 edges and no crossings: 1.8 ms),
  because lyon's sweep cost is superlinear in intersections and only the output size was capped (131 072
  vertices, reached after seconds).
- Fix (three layers):
  1. the per-item vertex cap now derives from the segment estimate: `min(131 072, 12 * segments + 1 024)`;
     a simple outline needs ~1 vertex per edge, intersection-dominated input aborts early (deterministic);
  2. wall-clock backstop inside `BoundedMeshBuilder` (`PATH_TESSELLATION_BUDGET`, 25 ms per tessellation,
     clock read every 32 emitted vertices);
  3. frame budget `PATH_FRAME_BUDGET` (120 ms of tessellation per frame); once spent, further items are dropped
     (`dropped_oversized_paths`), except items with at most `CHEAP_PATH_SEGMENTS` (256) estimated segments
     so hostile items cannot starve ordinary ones.
- Trade-off (inform, do not forbid): layers 2 and 3 are wall-clock based, hence non-deterministic. They fire
  only on hostile or extremely heavy input (a legitimate icon-sized path tessellates in microseconds), but on
  a very slow machine a legitimately complex path may be dropped, and then GPU output diverges from
  `oxiterm-fb`, which has no such limit. Layer 1 is deterministic.
- Tests: `ba_56_02_self_intersecting_fill_cannot_stall_the_frame` (n = 1 000 / 8 000 / 30 000, frame < 2 s and
  the next valid path still rendered), `ba_56_02_many_hostile_items_share_a_frame_budget` (400 hostile items).
  Measured after the fix: the three-star test plus the 400-item test finish in well under a second in release.

### BA-56-D (P3, test only) pre-existing dev-profile overflow
- `cpu_compare::gpu_atlas_grow_and_reset_mid_frame_matches_cpu` computed `80 + (ci*5) as u8` and
  `si as u8 * 40` with plain `u8` arithmetic, which panics in the dev profile. Replaced by explicit
  `wrapping_add` / `wrapping_mul` (identical values to the release build, so the CPU/GPU comparison is
  unchanged). Passes in dev and release.

## Attacks that found nothing (regression tests kept)
- `ba_56_03_hostile_path_zoo_never_breaks_later_items`: `f32::MAX` coordinates and stroke, infinite and negative
  stroke, empty list, only `Close`, 30 000 repeated `Close`, 32 000 repeated `MoveTo`, zero-length cubic, cusp cubic,
  collinear quad, denormals, sliver triangle: no panic, no stall, a later valid item always renders.
- `ba_56_04_image_between_path_runs_keeps_z_order_and_clip` and `ba_56_04_z_order_survives_the_1x_fallback_above_64_tiles`:
  Path / `PushClip` + `Legacy` image / `PopClip` / Path interleaving keeps z-order and clip in the SSAA path and
  in the direct 1x fallback (81 well-separated path tiles, above `MAX_SSAA_TILES_PER_FRAME`).
- `ba_56_05_extreme_texture_sizes_are_errors_not_panics`: 0xN, Nx0, 0x0, limit+1, `u32::MAX`, 65536x65536 uploads are errors;
  1x1 works; huge, NaN, infinite, zero-size and unbound `Legacy` rects are skipped or clamped without a panic.
- NaN / Inf coordinates, `MAX_PATH_CMDS`, the 64-tile fallback and the registry validation (C-03..C-05) were
  already covered and remained green.

## Open items (not fixed)
- BA-56-E (P3): `ensure_path_target` reallocates the SSAA scratch texture whenever the largest tile size
  changes between frames (up to 4 MiB). Making it grow-only needs a viewport on the scratch pass because
  `path.wgsl` maps the tile size to NDC; left as is (cost bounded, no leak).
- BA-56-F (P3, info): `bad_actor_52::b_leak_*` and `b_instance_buffers_never_shrink` measure process RSS and fail
  when the test binary runs its tests in parallel (also on the unmodified 65628a3). CI runs
  `--test-threads=1`, where they pass.
- BA-56-G (P3, info): thin strokes (<= 1 px) differ from `tiny-skia` hairlines as already documented in the
  implementation notes; no test change.
- The new tests produce no golden images.
