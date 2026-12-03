// Draws a registered RGBA8 texture into a rectangle of the target (Stage 8.3c `image_pipeline`).
//
// No filtering: every target pixel centre maps to one source texel with `textureLoad`, so the
// result is exact (1:1 copy when the sizes match, nearest-neighbour otherwise) and independent
// of the driver's sampler. Alpha is straight; the pipeline blends with the frame already drawn.

struct Params {
    // (x0, y0, x1, y1) of the destination rectangle in target pixels (top-left origin).
    dst: vec4<f32>,
    // (target width, target height, source width, source height).
    sizes: vec4<f32>,
}

@group(0) @binding(0)
var<uniform> params: Params;

@group(0) @binding(1)
var src: texture_2d<f32>;

struct VertexOutput {
    @builtin(position) clip_pos: vec4<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VertexOutput {
    var corner = vec2<f32>(0.0, 0.0);
    switch vid {
        case 0u: { corner = vec2<f32>(0.0, 0.0); }
        case 1u: { corner = vec2<f32>(1.0, 0.0); }
        case 2u: { corner = vec2<f32>(0.0, 1.0); }
        case 3u: { corner = vec2<f32>(1.0, 0.0); }
        case 4u: { corner = vec2<f32>(1.0, 1.0); }
        default: { corner = vec2<f32>(0.0, 1.0); }
    }
    let px = mix(params.dst.xy, params.dst.zw, corner);
    let ndc_x = (px.x / params.sizes.x) * 2.0 - 1.0;
    let ndc_y = 1.0 - (px.y / params.sizes.y) * 2.0;
    var out: VertexOutput;
    out.clip_pos = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    return out;
}

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let size = params.dst.zw - params.dst.xy;
    let rel = (pos.xy - params.dst.xy) / size;
    let max_x = i32(params.sizes.z) - 1;
    let max_y = i32(params.sizes.w) - 1;
    let sx = clamp(i32(floor(rel.x * params.sizes.z)), 0, max_x);
    let sy = clamp(i32(floor(rel.y * params.sizes.w)), 0, max_y);
    return textureLoad(src, vec2<i32>(sx, sy), 0);
}
