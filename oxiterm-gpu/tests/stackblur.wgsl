// StackBlur (stackblur-canvas 3.0.1, `processImageDataRGBA`) as a compute kernel: ONE pass, run
// twice (rows, then columns; see tests/stackblur.rs). Exact to the byte against the original.
//
// The original's ring buffer ("stack") is only a cache of the clamped source pixels, so the three
// running sums can be kept without it (all u32, exact):
//   sum(x)    = sum over k in -r..r of (r + 1 - |k|) * p[clamp(x + k)]       (the triangular weights)
//   outSum(x) = sum over k in -r..0 of p[clamp(x + k)]
//   inSum(x)  = sum over k in 1..r of p[clamp(x + k)]
// and, with p(i) = p[clamp(i)], the original's update after writing pixel x is
//   sum -= outSum; outSum -= p(x - r); inSum += p(x + r + 1); sum += inSum; outSum += p(x + 1); inSum -= p(x + 1).
// An invocation owns `chunk` consecutive pixels of one line (a row for the horizontal pass, a
// column for the vertical one): it seeds the three sums at its first pixel by direct clamped reads
// (2r + 2 reads) and then slides. chunk = line length is the original's one-thread-per-line;
// chunk = 1 is a pure gather. Every chunk size gives the same bytes.
//
// Value of a pixel: a = (sumA * mul mod 2^32) >> shg (the original multiplies in doubles and
// reduces to 32 bits before the shift; u32 multiplication wraps the same way; for every radius
// 1..254 the product never reaches 2^32 anyway, checked by the host test). Colour c = (sumC * mul)
// >> shg, stored as round_half_even(c * (255 / a)) clamped to a byte, a double-precision
// expression that WGSL cannot evaluate, so it is a 256 x 256 byte table built on the host from the
// literal f64 expression (index a * 256 + c; a = 0 gives 0). Both a and c are at most 255.

struct Params {
    radius: u32,
    mul: u32,
    shg: u32,
    vertical: u32,
    chunk: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
}

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var out_tex: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(2) var<uniform> params: Params;
@group(0) @binding(3) var<storage, read> unpremul: array<u32, 16384>;

var<private> dims: vec2<i32>;

// Pixel `pos` (clamped to the line) of line `line`, as four 0..255 integers.
fn ld(line: i32, pos: i32) -> vec4<u32> {
    let n = select(dims.x, dims.y, params.vertical != 0u);
    let q = clamp(pos, 0, n - 1);
    let p = select(vec2<i32>(q, line), vec2<i32>(line, q), params.vertical != 0u);
    return vec4<u32>(round(textureLoad(src_tex, p, 0) * 255.0));
}

fn table_byte(a: u32, c: u32) -> u32 {
    let i = (min(a, 255u) << 8u) | min(c, 255u);
    return (unpremul[i >> 2u] >> ((i & 3u) * 8u)) & 255u;
}

@compute @workgroup_size(64, 1, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    dims = vec2<i32>(textureDimensions(src_tex));
    let vertical = params.vertical != 0u;
    let n = select(dims.x, dims.y, vertical);
    let lines = select(dims.y, dims.x, vertical);
    let line = i32(id.x);
    if (line >= lines) { return; }
    // The host already clamps both (`dispatch_geometry`, `check_radius`); the kernel does not trust
    // it: a chunk of 2^31 or more turned negative in `i32(...)` and wrote nothing (BAD ACTOR S2-01),
    // and a made-up radius of 10^9 made every invocation seed for 10^9 steps (S2-02).
    let chunk = clamp(params.chunk, 1u, u32(n));
    let x0 = i32(id.y * chunk);
    if (x0 >= n) { return; }
    let x1 = min(x0 + i32(chunk), n);
    let r = i32(min(params.radius, 254u));
    let rp1 = u32(r + 1);

    let c0 = ld(line, x0);
    var sum = c0 * rp1;
    var out_sum = c0;
    var in_sum = vec4<u32>(0u);
    for (var k = 1; k <= r; k = k + 1) {
        let a = ld(line, x0 - k);
        let b = ld(line, x0 + k);
        out_sum = out_sum + a;
        in_sum = in_sum + b;
        sum = sum + (a + b) * u32(r + 1 - k);
    }

    for (var x = x0; x < x1; x = x + 1) {
        let v = (sum * params.mul) >> vec4<u32>(params.shg);
        let a = v.w;
        var o = vec4<u32>(0u, 0u, 0u, min(a, 255u));
        if (a != 0u) {
            o = vec4<u32>(table_byte(a, v.x), table_byte(a, v.y), table_byte(a, v.z), min(a, 255u));
        }
        let q = select(vec2<i32>(x, line), vec2<i32>(line, x), vertical);
        textureStore(out_tex, q, vec4<f32>(o) / 255.0);

        if (x + 1 < x1) {
            sum = sum - out_sum;
            out_sum = out_sum - ld(line, x - r);
            in_sum = in_sum + ld(line, x + r + 1);
            sum = sum + in_sum;
            let s = ld(line, x + 1);
            out_sum = out_sum + s;
            in_sum = in_sum - s;
        }
    }
}
