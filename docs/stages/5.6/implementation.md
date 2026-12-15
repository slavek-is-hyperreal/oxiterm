# Stage 5.6: `Path` via `lyon_tessellation`, Images as Textures

Status: Implemented in `oxiterm-gpu`, verified against `oxiterm-fb` on Mesa `llvmpipe` (LLVM 20.1.2 / Mesa 25.2.8). Two new PNG golden candidates (`paths_56.new.png`, `media_zorder_56.new.png`) await lead inspection and blessing (`OXI_BLESS_GPU=1`).

## 1. Scope & Deliverables

- **`DisplayItem::Path` in `GpuSink`** (`oxiterm-gpu/src/path.rs`, `oxiterm-gpu/src/sink.rs`, `oxiterm-gpu/src/shaders/{path,composite}.wgsl`):
  - Full support for `PathCmd::{MoveTo, LineTo, QuadTo, CubicTo, Close}` using `lyon_tessellation = "1.0.23"` (permissive `MIT OR Apache-2.0` license; transitive crates `lyon_path 1.0.19`, `lyon_geom 1.0.20`, `euclid 0.22.14`, `float_next_after 1.0.0`, all permissive).
  - Fill rule: `FillRule::NonZero` (matching `tiny-skia::FillRule::Winding` in `oxiterm-fb`), supporting self-overlapping polygons (e.g., 5-point star) and opposite-winding holes.
  - Stroke style: `LineCap::Butt`, `LineJoin::Miter`, `PATH_FLATTEN_TOLERANCE = 0.025` px, and `with_miter_limit(2.0)`. (`lyon_tessellation` compares `half_miter / stroke_width` against `miter_limit`, whereas SVG and `tiny-skia` compare `full_miter / stroke_width = half_miter / half_width` against `4.0`; `2.0` produces matching bevel fallbacks on acute corners such as 5-point star tips.)
- **Images and Video Frames as Textures** (`oxiterm-gpu/src/texture.rs`, `oxiterm-gpu/src/sink.rs`):
  - `GpuTextureRegistry::{upload_rgba8, upload_image, upload_png, write_image}` for uploading decoded images (`PNG`/RGBA8) and updating streaming video frames in place without reallocation.
  - [`NodeTexture`] bindings (`{ node: NodeId, id: TextureId }`) consumed by `GpuSink::{render_with_node_textures, render_cells_with_node_textures, render_into_view_with_node_textures}`.
  - `DisplayItem::Legacy { node, content }` renders bound textures through `ImagePipeline` directly inside the `DisplayList` batch stream, inheriting `PushClip`/`PopClip` hardware scissor rects and exact z-order against `Fill`, `Border`, `Text`, and `Path` items (resolving the GUI limitation where media overlays stayed on top of higher `z-index` windows).
- **Documented Limit 5.2 B-09** (`oxiterm-gpu/src/atlas.rs`, `oxiterm-gpu/src/sink.rs`, `oxiterm-gpu/README.md`):
  - Glyphs whose scaled pixel size exceeds `MAX_GLYPH_PX` (`512.0` px) are skipped intentionally and counted in `FrameStats::dropped_oversized_glyphs` (matching `oxiterm-fb` to prevent single-glyph atlas/memory DoS).

## 2. Anti-Aliasing Strategy & Empirical Comparison

`lyon_tessellation` outputs un-antialiased triangles. Several AA designs were implemented and measured against `oxiterm-fb::Rasterizer` (`tiny-skia`) under Stage 5.2 tolerances (`CHANNEL_TOLERANCE = 4`, `MAX_DIFF_PERCENT = 0.5%`):

| Strategy | Coverage Grid | Showcase@1x Diff (442x400 / 80x24) | Transient VRAM Cap | Verdict |
|---|---|---|---|---|
| **1x + 4x MSAA** | 4 samples/px (rotated Vulkan MSAA) | `1.7969%`, `max=171` (442x400) | O(viewport × 16 B) | Too coarse (only 5 coverage steps: `0, 25, 50, 75, 100%`). |
| **Tiled 4x SSAA × 4x MSAA** | 64 samples/px | `2.0962%`, `max=57` (442x400) | 20 MiB (`1024×1024`×4×5) | Diverged from `tiny-skia`'s 4×4 grid on fractional axis-aligned edges (`item #5`: `296` px vs `0` px). |
| **Tiled 4x4 SSAA** *(chosen)* | 16 regular samples/px `{0.125, 0.375, 0.625, 0.875}²` | **`0.4245%` @ 1.0x**, **`0.2856%` @ 1.5x**, **`0.2282%` @ 2.0x** (80x24) | **4 MiB** (`1024×1024` `sample_count=1`) | **Chosen**: matches `tiny-skia`'s 4× supersampled grid (`0.000%` on axis-aligned rects/holes), no MSAA extension dependency, bounded 4 MiB VRAM. |

How Tiled `4×4` SSAA works:
1. Consecutive `BatchKind::Path` runs compute the tight union bounding box of their vertices (already clipped to active scissor rects), partitioned into tiles of at most `PATH_MAX_TILE_PX = 256` logical pixels (`<= 1024 × 1024` offscreen target at `PATH_SSAA = 4`, capped to `device.limits().max_texture_dimension_2d / 4`).
2. Each tile renders into the reusable single-sampled `PathScratchTarget` (`Rgba8Unorm` or `Bgra8Unorm`) cleared to `TRANSPARENT`, transforming pixel coords via a dynamic-offset `PathTileUniform` buffer (`path.wgsl`) and translating batch scissors to `(ix - tx0) * 4`.
3. `composite.wgsl` downsamples the `4×4` texel block using `textureLoad` (averaging `16` subpixels with exact premultiplied alpha) and blends onto the main target with `premultiplied_blend_state()`, coalescing immediately following `Sdf`/`Glyph`/`Image` batches onto the same render pass when possible.
4. Both `fill` and `stroke` of a `Path` render directly into the 16 subpixel slots before downsampling, avoiding Porter-Duff conflation along shared fill/stroke edges.

Trade-offs:
- Coverage is quantized to 16 steps (`1/16`); curves can differ by ~`0.15–0.25` px from `tiny-skia`'s `PathStroker` (which flattens/offsets curves at ~`0.25` px tolerance) or on strokes `<= 1.0` px where `tiny-skia` switches to 1 px alpha-scaled hairlines.
- If a pathological scene emits more than `MAX_SSAA_TILES_PER_FRAME = 64` tiles (up to 4 MiB target area across `2048×2048` px of active paths), `GpuSink` degrades cleanly to direct `1x` rendering without allocating extra GPU passes or VRAM.

## 3. GLES 3.0 / WebGL2 Compliance

All pipelines added or modified for Stage 5.6 remain within `downlevel_webgl2_defaults()`:
- Vertex + fragment shaders only (`path.wgsl`, `composite.wgsl`, `image.wgsl`); no storage buffers (`var<storage>`).
- Uniform buffers only (`PathTileUniform` with dynamic offset aligned to `min_uniform_buffer_offset_alignment`); no multisample resolve attachments or filterable/depth extensions required; `textureLoad` (`texelFetch`) requires no sampler.
- `base_vertex` stays `0` on `draw_indexed`; vertex attributes use standard `Float32x2` + `Float32x4`.

## 4. Hostile Input & `GpuTextureRegistry` Security Controls

- **O(1) pre-tessellation limits** (`src/path.rs`):
  - `cmds.len() > MAX_PATH_CMDS` (`32_768`) immediately increments `FrameStats::dropped_oversized_paths` and returns before touching `LyonPath::builder()` or allocating.
  - Non-finite (`NaN`/`Inf`) coordinates or stroke widths reject the entire path before tessellation (`PathSkip::Ignored`, matching `oxiterm-fb`).
  - Coordinates are clamped to `±LIM_PX` (`±1e5` px) and strokes to `MAX_STROKE_PX` (`1e4` px) before building geometry.
  - Malformed command sequences (`Close` before `MoveTo`, `LineTo` without open subpath, consecutive `MoveTo`) are normalized safely without panicking.
- **Bounded tessellation & buffer reclaim**:
  - `BoundedMeshBuilder` halts both `FillTessellator` and `StrokeTessellator` and rolls back emitted vertices/indices cleanly if per-item caps (`MAX_PATH_VERTICES_PER_ITEM = 131_072`, `MAX_PATH_INDICES_PER_ITEM = 393_216`) are exceeded.
  - Vertex/index pass buffers flush mid-frame cleanly (`max_path_vertices_per_pass = 262_144`, `max_path_indices_per_pass = 786_432`, further clamped to `device.limits().max_buffer_size`).
  - `maybe_shrink_buffers()` destroys `PathScratchTarget` and `path_tile_buf` after `SHRINK_AFTER_LOW_FRAMES = 4` non-path frames.
- **`GpuTextureRegistry` validation**:
  - Rejects `upload_rgba8` with mismatched byte length before allocating GPU memory.
  - Rejects `write_image` on dimension mismatch (`width != tex_w || height != tex_h`).
  - Rejects `render*_with_node_textures` on foreign `GpuContext`, foreign `GpuTextureRegistry`, stale/removed generational `TextureId`, or `bindings.len() > MAX_TEXTURE_DRAWS`.
  - `ImagePipeline::draw` guards non-finite bounds (`!(x1 - x).is_finite() || !(y1 - y).is_finite()`).

## 5. Verification & New Candidate Goldens

### Candidate Goldens (Pending Lead Review)

- `oxiterm-gpu/tests/golden/paths_56.new.png` (`golden_paths_56`, 768×480 @ 1.0x): renders a rounded navy container holding a red/gold triangle, cyan QuadTo arch, emerald CubicTo ribbon, purple self-overlapping 5-point star with beveled white stroke (`NonZero`), orange opposite-winding polygon with hole, green Butt/Miter zigzag polyline, `PushClip`-cropped crimson triangle, a higher z-order blue card with `"Over Path!"` text, and a bottom cyan CubicTo curve.
- `oxiterm-gpu/tests/golden/media_zorder_56.new.png` (`golden_media_zorder_56`, 768×480 @ 1.0x): renders a checkerboard/gradient RGBA8 image texture (`NodeId(10)`) clipped on its right edge by `PushClip`/`PopClip`, overlaid by a yellow/navy vector `Path` play triangle, a three-band video frame (`NodeId(20)`) updated via `write_image`, and a higher `z-index` floating blue modal window (`Fill` + rounded `Border` + `"Window Over Media"` text) cleanly occluding both media surfaces.

Existing 6 goldens (`index`, `features`, `counter`, `showcase`, `styles`, `input` — 13 tests across plain, `ForcedGraphicsOnly`, `Negotiated`, and gate unit tests) remain untouched and pass cleanly.

### Measured Differential Parity (`oxiterm-gpu/tests/cpu_compare.rs`, `--release` on `llvmpipe`)

- `paths_showcase@1.0x` (768×480): `1565/368640 (0.4245%), max_ch_diff=147` <= `0.5%`
- `paths_showcase@1.5x` (1152×720): `2369/829440 (0.2856%), max_ch_diff=187` <= `0.5%`
- `paths_showcase@2.0x` (1536×960): `3365/1474560 (0.2282%), max_ch_diff=213` <= `0.5%`
- `paths_polygons_clipped@1.0x` (384×320): `236/122880 (0.1921%), max_ch_diff=33` <= `0.5%`
- `paths_hostile_edge_cases` (192×200): `0/38400 (0.0000%), max_ch_diff=1` <= `0.5%`

## 6. Open Items & BAD ACTOR Risks

1. **Hairline stroke (`<= 1.0` px) divergence from `oxiterm-fb`**: `oxiterm-fb` runs `tiny-skia`'s 1 px alpha-scaled hairline branch for `width <= 1.0` px (`width + 0.001`), whereas `lyon` always tessellates true geometric width (`0.96` px at `0.1` cell width @ 1.0x). Kept true geometric width on GPU; UI themes drawing thin hairlines should expect slight alpha vs subpixel width differences until aligned if needed.
2. **Dense `CubicTo` curve parity & flattening budget**: `lyon` at `PATH_FLATTEN_TOLERANCE = 0.025` is more accurate than `tiny-skia`'s ~`0.25` px offset approximation, which causes localized per-edge pixel differences (`max_ch_diff` up to ~`213` on tangent intersections). Very high-curvature cubics still stay bounded by `MAX_PATH_VERTICES_PER_ITEM` (`131_072`).
3. **SSAA tile budget fallback (`MAX_SSAA_TILES_PER_FRAME = 64`)**: If an untrusted caller spreads paths over a huge canvas (`> 2048×2048` px of active tiles), `GpuSink` drops back to un-antialiased `1x` direct path draws (`path_pipeline`) rather than risking pass explosion/hang; visual quality degrades only past the 64-tile DoS boundary.
4. **Clamped extreme `1e20` strokes**: Extreme `1e20` coords/strokes clamp to `±1e5` / `1e4` px safely without panic or hang (`primitives::hostile_paths_are_rejected_or_bounded_without_panic_or_oom`), though miter/bevel tangents amplified across 5,000 px half-widths can differ numerically from `tiny-skia` due to `f32` precision at `1e5`.
5. **Upstream `oxiterm-proto` / `oxiterm-gui` wiring**: `GpuSink` now provides `render*_with_node_textures` for `DisplayItem::Legacy`; wiring decoded `oxiterm-gui` image/video handles into `GpuTextureRegistry` + `NodeTexture` bindings belongs to the GUI/window compositor stage (5.3/media integration). Also note pre-existing debug overflow in `cpu_compare::gpu_atlas_grow_and_reset_mid_frame_matches_cpu` (`u8` arithmetic in test helper, passes in `--release`).
6. **Candidate golden blessing**: `paths_56.new.png` and `media_zorder_56.new.png` require lead review and blessing before Stage 5.6 CI green status on `--test golden`.
