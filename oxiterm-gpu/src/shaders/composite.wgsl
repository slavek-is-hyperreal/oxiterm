// Downsamples and composites a resolved premultiplied-alpha RGBA tile (4x SSAA x 4x MSAA)
// over the destination render target using `textureLoad` (GLES 3.0 / WebGL2 compatible,
// no sampler, no storage buffers).

struct PathTileGlobals {
    // xy = tile origin in destination surface pixels, zw = logical tile buffer size.
    origin_size: vec4<f32>,
    // x = SSAA scale factor (e.g. 4.0), yzw = padding.
    params: vec4<f32>,
}

@group(0) @binding(0)
var resolved_tex: texture_2d<f32>;

@group(1) @binding(0)
var<uniform> tile: PathTileGlobals;

struct VertexOutput {
    @builtin(position) clip_pos: vec4<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VertexOutput {
    var pos = vec2<f32>(-1.0, -1.0);
    switch vid {
        case 0u: { pos = vec2<f32>(-1.0, -1.0); }
        case 1u: { pos = vec2<f32>(3.0, -1.0); }
        default: { pos = vec2<f32>(-1.0, 3.0); }
    }
    var out: VertexOutput;
    out.clip_pos = vec4<f32>(pos, 0.0, 1.0);
    return out;
}

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let factor = max(i32(tile.params.x), 1);
    let base = (vec2<i32>(pos.xy) - vec2<i32>(tile.origin_size.xy)) * factor;
    var acc = vec4<f32>(0.0);
    for (var dy: i32 = 0; dy < factor; dy = dy + 1) {
        for (var dx: i32 = 0; dx < factor; dx = dx + 1) {
            acc = acc + textureLoad(resolved_tex, base + vec2<i32>(dx, dy), 0);
        }
    }
    let out_c = acc / f32(factor * factor);
    if out_c.a <= 0.0 {
        discard;
    }
    return out_c;
}
