// Tessellated vector-path shader (GLES 3.0 / WebGL2 compatible: no storage buffers).
//
// Renders triangles emitted by `lyon_tessellation` (fills and strokes) in surface pixel
// coordinates (top-left origin, +Y down) into a tiled 4x supersampled 4x MSAA scratch target
// (or 1x direct fallback). Subpixel anti-aliasing (64 samples/pixel when 4x MSAA is supported,
// 16 samples/pixel otherwise) is resolved via 4x4 box filtering in `composite.wgsl`.

struct PathTileGlobals {
    // xy = tile origin in surface pixels (tx0, ty0), zw = logical size mapped to target [-1..1].
    origin_size: vec4<f32>,
    // x = SSAA scale factor, yzw = padding (32-byte uniform struct).
    params: vec4<f32>,
}

@group(0) @binding(0)
var<uniform> tile: PathTileGlobals;

struct VertexInput {
    @location(0) pos: vec2<f32>,
    @location(1) color: vec4<f32>,
}

struct VertexOutput {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) color: vec4<f32>,
}

@vertex
fn vs_main(v: VertexInput) -> VertexOutput {
    let ndc_x = ((v.pos.x - tile.origin_size.x) / tile.origin_size.z) * 2.0 - 1.0;
    let ndc_y = 1.0 - ((v.pos.y - tile.origin_size.y) / tile.origin_size.w) * 2.0;

    var out: VertexOutput;
    out.clip_pos = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.color = v.color;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    return in.color;
}
