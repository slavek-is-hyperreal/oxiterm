//! CPU side of the StackBlur work (stage 8.3c slice 2): the tables, the literal port of the
//! original (`stackblur_reference`), the definition (`stackblur_direct`) and the optimised
//! multi-threaded CPU blur (`stackblur_fast_into`). Shared by `tests/stackblur.rs`.
#![allow(dead_code, clippy::pedantic, clippy::needless_range_loop, clippy::too_many_arguments, clippy::type_complexity, clippy::chunks_exact_to_as_chunks)]

use std::path::PathBuf;

/// `mulTable` of stackblur-canvas 3.0.1 (`upstream/stackblur.mjs`; a test compares them).
pub const MUL_TABLE: [u32; 255] = [
    512, 512, 456, 512, 328, 456, 335, 512, 405, 328, 271, 456, 388, 335, 292, 512, 454, 405, 364,
    328, 298, 271, 496, 456, 420, 388, 360, 335, 312, 292, 273, 512, 482, 454, 428, 405, 383, 364,
    345, 328, 312, 298, 284, 271, 259, 496, 475, 456, 437, 420, 404, 388, 374, 360, 347, 335, 323,
    312, 302, 292, 282, 273, 265, 512, 497, 482, 468, 454, 441, 428, 417, 405, 394, 383, 373, 364,
    354, 345, 337, 328, 320, 312, 305, 298, 291, 284, 278, 271, 265, 259, 507, 496, 485, 475, 465,
    456, 446, 437, 428, 420, 412, 404, 396, 388, 381, 374, 367, 360, 354, 347, 341, 335, 329, 323,
    318, 312, 307, 302, 297, 292, 287, 282, 278, 273, 269, 265, 261, 512, 505, 497, 489, 482, 475,
    468, 461, 454, 447, 441, 435, 428, 422, 417, 411, 405, 399, 394, 389, 383, 378, 373, 368, 364,
    359, 354, 350, 345, 341, 337, 332, 328, 324, 320, 316, 312, 309, 305, 301, 298, 294, 291, 287,
    284, 281, 278, 274, 271, 268, 265, 262, 259, 257, 507, 501, 496, 491, 485, 480, 475, 470, 465,
    460, 456, 451, 446, 442, 437, 433, 428, 424, 420, 416, 412, 408, 404, 400, 396, 392, 388, 385,
    381, 377, 374, 370, 367, 363, 360, 357, 354, 350, 347, 344, 341, 338, 335, 332, 329, 326, 323,
    320, 318, 315, 312, 310, 307, 304, 302, 299, 297, 294, 292, 289, 287, 285, 282, 280, 278, 275,
    273, 271, 269, 267, 265, 263, 261, 259,
];

/// `shgTable` of stackblur-canvas 3.0.1.
pub const SHG_TABLE: [u32; 255] = [
    9, 11, 12, 13, 13, 14, 14, 15, 15, 15, 15, 16, 16, 16, 16, 17, 17, 17, 17, 17, 17, 17, 18, 18,
    18, 18, 18, 18, 18, 18, 18, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 20, 20, 20,
    20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 21, 21, 21, 21, 21, 21, 21, 21, 21,
    21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 22, 22, 22, 22, 22, 22,
    22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22,
    22, 22, 22, 22, 22, 22, 22, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23,
    23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23,
    23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24,
    24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24,
    24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24,
    24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24,
];

pub const MAX_RADIUS: usize = 254;

/// `std-preview/stackblur/` of this checkout.
pub fn stackblur_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../std-preview/stackblur")
}

/// What a store into the original's `Uint8ClampedArray` does: NaN gives 0, clamp to 0..=255, round
/// half to even.
pub fn clamp_byte(x: f64) -> u8 {
    if x.is_nan() {
        0
    } else {
        x.clamp(0.0, 255.0).round_ties_even() as u8
    }
}

/// The un-premultiply of the original, `c * (255 / a)` in doubles, stored as a byte.
pub fn unpremul_exact(a: u32, c: u32) -> u8 {
    if a == 0 {
        0
    } else {
        clamp_byte(f64::from(c) * (255.0 / f64::from(a)))
    }
}

/// `table[a * 256 + c] == unpremul_exact(a, c)` for `a, c` in 0..=255. Both are at most 255 for every
/// radius (`255 * (r + 1)^2 * MUL[r] >> SHG[r] <= 255`, checked by a test), so the domain is complete.
/// WGSL has no doubles, so the GPU reads this table; the CPU paths use it too.
pub fn unpremul_table() -> Vec<u8> {
    let mut t = vec![0u8; 256 * 256];
    for a in 0..256u32 {
        for c in 0..256u32 {
            t[(a * 256 + c) as usize] = unpremul_exact(a, c);
        }
    }
    t
}

/// `(sum * mul mod 2^32) >> shg`, the original's `sum * mulSum >>> shgSum`.
#[inline]
fn shifted(sum: u32, mul: u32, shg: u32) -> u32 {
    sum.wrapping_mul(mul) >> shg
}

/// One output pixel from the four weighted sums (R, G, B, A).
#[inline]
fn pixel_from_sums(sum: [u32; 4], mul: u32, shg: u32, table: &[u8]) -> [u8; 4] {
    let a = shifted(sum[3], mul, shg).min(255);
    let row = &table[(a as usize) << 8..][..256];
    let c = |i: usize| row[shifted(sum[i], mul, shg).min(255) as usize];
    [c(0), c(1), c(2), a as u8]
}

// ------------------------------------------------------------------------------------- reference

/// Literal port of `processImageDataRGBA` (ring buffer, `f64` arithmetic, clamped stores), in
/// place. Requires `width >= 1`, `height >= 2`, `radius` in 1..=254 (the original's contract).
pub fn stackblur_reference(px: &mut [u8], width: usize, height: usize, radius: usize) {
    assert!(
        width >= 1 && height >= 2 && (1..=MAX_RADIUS).contains(&radius),
        "out of the original's contract"
    );
    assert_eq!(px.len(), width * height * 4);
    let div = 2 * radius + 1;
    let (wm1, hm1, rp1) = (width - 1, height - 1, radius + 1);
    let sum_factor = (rp1 * (rp1 + 1) / 2) as i64;
    let rp1i = rp1 as i64;
    let (mul, shg) = (i64::from(MUL_TABLE[radius]), SHG_TABLE[radius]);
    let sh = |s: i64| -> u32 { (((s * mul) as u64 & 0xffff_ffff) as u32) >> shg };
    let next = |i: usize| (i + 1) % div;
    let get = |px: &[u8], p: usize| {
        [
            i64::from(px[p]),
            i64::from(px[p + 1]),
            i64::from(px[p + 2]),
            i64::from(px[p + 3]),
        ]
    };
    let mut stack = vec![[0i64; 4]; div];
    let stack_end = rp1;

    let (mut yw, mut yi) = (0usize, 0usize);
    for _y in 0..height {
        let mut s = 0;
        let p0 = get(px, yi);
        for _ in 0..rp1 {
            stack[s] = p0;
            s = next(s);
        }
        let mut in_sum = [0i64; 4];
        let mut out_sum = p0.map(|v| rp1i * v);
        let mut sum = p0.map(|v| sum_factor * v);
        for i in 1..rp1 {
            let c = get(px, yi + (wm1.min(i) << 2));
            let rbs = (rp1 - i) as i64;
            stack[s] = c;
            for k in 0..4 {
                sum[k] += c[k] * rbs;
                in_sum[k] += c[k];
            }
            s = next(s);
        }
        let (mut stack_in, mut stack_out) = (0, stack_end);
        for x in 0..width {
            let a = sh(sum[3]);
            px[yi + 3] = clamp_byte(f64::from(a));
            if a != 0 {
                let f = 255.0 / f64::from(a);
                for k in 0..3 {
                    px[yi + k] = clamp_byte(f64::from(sh(sum[k])) * f);
                }
            } else {
                px[yi] = 0;
                px[yi + 1] = 0;
                px[yi + 2] = 0;
            }
            for k in 0..4 {
                sum[k] -= out_sum[k];
                out_sum[k] -= stack[stack_in][k];
            }
            let p = (yw + (x + radius + 1).min(wm1)) << 2;
            let c = get(px, p);
            stack[stack_in] = c;
            for k in 0..4 {
                in_sum[k] += c[k];
                sum[k] += in_sum[k];
            }
            stack_in = next(stack_in);
            let o = stack[stack_out];
            for k in 0..4 {
                out_sum[k] += o[k];
                in_sum[k] -= o[k];
            }
            stack_out = next(stack_out);
            yi += 4;
        }
        yw += width;
    }

    for x in 0..width {
        yi = x << 2;
        let p0 = get(px, yi);
        let mut out_sum = p0.map(|v| rp1i * v);
        let mut sum = p0.map(|v| sum_factor * v);
        let mut s = 0;
        for _ in 0..rp1 {
            stack[s] = p0;
            s = next(s);
        }
        let mut yp = width;
        let mut in_sum = [0i64; 4];
        for i in 1..=radius {
            yi = (yp + x) << 2;
            let rbs = (rp1 - i) as i64;
            let c = get(px, yi);
            stack[s] = c;
            for k in 0..4 {
                sum[k] += c[k] * rbs;
                in_sum[k] += c[k];
            }
            s = next(s);
            if i < hm1 {
                yp += width;
            }
        }
        let (mut stack_in, mut stack_out) = (0, stack_end);
        let mut yi = x;
        for y in 0..height {
            let p = yi << 2;
            let a = sh(sum[3]);
            px[p + 3] = clamp_byte(f64::from(a));
            if a > 0 {
                let f = 255.0 / f64::from(a);
                for k in 0..3 {
                    px[p + k] = clamp_byte(f64::from(sh(sum[k])) * f);
                }
            } else {
                px[p] = 0;
                px[p + 1] = 0;
                px[p + 2] = 0;
            }
            for k in 0..4 {
                sum[k] -= out_sum[k];
                out_sum[k] -= stack[stack_in][k];
            }
            let p = (x + (y + rp1).min(hm1) * width) << 2;
            let c = get(px, p);
            stack[stack_in] = c;
            for k in 0..4 {
                in_sum[k] += c[k];
                sum[k] += in_sum[k];
            }
            stack_in = next(stack_in);
            let o = stack[stack_out];
            for k in 0..4 {
                out_sum[k] += o[k];
                in_sum[k] -= o[k];
            }
            stack_out = next(stack_out);
            yi += width;
        }
    }
}

// ---------------------------------------------------------------------------------------- direct

/// The definition, without any sliding window: every output is the triangular weights over the
/// clamped taps (`sum = sum over k in -r..=r of (r + 1 - |k|) * p[clamp(x + k)]`), the same value
/// function, two passes. O(r) per pixel; any height >= 1 (clamped).
pub fn stackblur_direct(src: &[u8], width: usize, height: usize, radius: usize) -> Vec<u8> {
    if radius == 0 {
        return src.to_vec();
    }
    assert!(radius <= MAX_RADIUS);
    let (mul, shg) = (MUL_TABLE[radius], SHG_TABLE[radius]);
    let table = unpremul_table();
    let line = |input: &[u8], out: &mut [u8], n: usize, at: &dyn Fn(usize) -> usize| {
        for x in 0..n {
            let mut sum = [0u32; 4];
            for k in -(radius as i64)..=radius as i64 {
                let q = (x as i64 + k).clamp(0, n as i64 - 1) as usize;
                let w = (radius as i64 + 1 - k.abs()) as u32;
                for c in 0..4 {
                    sum[c] += w * u32::from(input[at(q) + c]);
                }
            }
            out[at(x)..at(x) + 4].copy_from_slice(&pixel_from_sums(sum, mul, shg, &table));
        }
    };
    let mut mid = vec![0u8; src.len()];
    for y in 0..height {
        line(src, &mut mid, width, &|q| (y * width + q) * 4);
    }
    let mut out = vec![0u8; src.len()];
    for x in 0..width {
        line(&mid, &mut out, height, &|q| (q * width + x) * 4);
    }
    out
}

// ------------------------------------------------------------------------------------------ fast

/// Horizontal pass of rows `first..end` from `src` into `dst` (those rows only, `dst` starts at row
/// `first`). Sliding sums, O(1) per pixel.
fn rows_pass(
    src: &[u8],
    width: usize,
    first: usize,
    end: usize,
    radius: usize,
    table: &[u8],
    dst: &mut [u8],
) {
    let (mul, shg) = (MUL_TABLE[radius], SHG_TABLE[radius]);
    let rp1 = (radius + 1) as u32;
    let wm1 = width - 1;
    for y in first..end {
        let row = &src[y * width * 4..][..width * 4];
        let out = &mut dst[(y - first) * width * 4..][..width * 4];
        let ld = |i: usize| -> [u32; 4] {
            let p = i.min(wm1) * 4;
            [
                u32::from(row[p]),
                u32::from(row[p + 1]),
                u32::from(row[p + 2]),
                u32::from(row[p + 3]),
            ]
        };
        let c0 = ld(0);
        let mut sum = c0.map(|v| v * rp1);
        let mut out_sum = c0;
        let mut in_sum = [0u32; 4];
        for k in 1..=radius {
            let b = ld(k);
            for c in 0..4 {
                out_sum[c] += c0[c];
                in_sum[c] += b[c];
                sum[c] += (c0[c] + b[c]) * (rp1 - k as u32);
            }
        }
        for x in 0..width {
            out[x * 4..x * 4 + 4].copy_from_slice(&pixel_from_sums(sum, mul, shg, table));
            let a_out = ld(x.saturating_sub(radius));
            let new_in = ld(x + radius + 1);
            let s = ld(x + 1);
            for c in 0..4 {
                sum[c] = sum[c]
                    .wrapping_sub(out_sum[c])
                    .wrapping_add(in_sum[c])
                    .wrapping_add(new_in[c]);
                out_sum[c] = out_sum[c].wrapping_sub(a_out[c]).wrapping_add(s[c]);
                in_sum[c] = in_sum[c].wrapping_add(new_in[c]).wrapping_sub(s[c]);
            }
        }
    }
}

/// Raw pointer that may cross threads; every use writes a disjoint set of bytes (see `cols_pass`).
struct SharedOut(*mut u8);
unsafe impl Send for SharedOut {}
unsafe impl Sync for SharedOut {}

/// Vertical pass over the pixel columns `c0..c1` of every row: the three sums are vectors over the
/// columns, so the update loop is a plain loop over slices (auto-vectorised).
fn cols_pass(
    src: &[u8],
    width: usize,
    height: usize,
    c0: usize,
    c1: usize,
    radius: usize,
    table: &[u8],
    out: &SharedOut,
) {
    let (mul, shg) = (MUL_TABLE[radius], SHG_TABLE[radius]);
    let rp1 = (radius + 1) as u32;
    let lanes = (c1 - c0) * 4;
    let seg = |y: usize| &src[y * width * 4 + c0 * 4..][..lanes];
    let hm1 = height - 1;
    let first = seg(0);
    let mut sum: Vec<u32> = first.iter().map(|&v| u32::from(v) * rp1).collect();
    let mut out_sum: Vec<u32> = first.iter().map(|&v| u32::from(v)).collect();
    let mut in_sum = vec![0u32; lanes];
    for k in 1..=radius {
        let b = seg(k.min(hm1));
        let wgt = rp1 - k as u32;
        for i in 0..lanes {
            out_sum[i] += u32::from(first[i]);
            in_sum[i] += u32::from(b[i]);
            sum[i] += (u32::from(first[i]) + u32::from(b[i])) * wgt;
        }
    }
    for y in 0..height {
        // SAFETY: this thread owns columns c0..c1 of every row; no other thread writes these bytes,
        // and `out` points to a buffer of width * height * 4 bytes that outlives the scope.
        let dst =
            unsafe { std::slice::from_raw_parts_mut(out.0.add(y * width * 4 + c0 * 4), lanes) };
        for (p, d) in dst.chunks_exact_mut(4).enumerate() {
            let s = [sum[p * 4], sum[p * 4 + 1], sum[p * 4 + 2], sum[p * 4 + 3]];
            d.copy_from_slice(&pixel_from_sums(s, mul, shg, table));
        }
        if y + 1 < height {
            let a_out = seg(y.saturating_sub(radius));
            let new_in = seg((y + radius + 1).min(hm1));
            let s = seg(y + 1);
            for i in 0..lanes {
                let (ao, ni, sv) = (u32::from(a_out[i]), u32::from(new_in[i]), u32::from(s[i]));
                sum[i] = sum[i]
                    .wrapping_sub(out_sum[i])
                    .wrapping_add(in_sum[i])
                    .wrapping_add(ni);
                out_sum[i] = out_sum[i].wrapping_sub(ao).wrapping_add(sv);
                in_sum[i] = in_sum[i].wrapping_add(ni).wrapping_sub(sv);
            }
        }
    }
}

/// Optimised CPU StackBlur: `src` to `out` through the scratch `mid`, on `threads` threads (bands
/// of rows for the horizontal pass, bands of pixel columns for the vertical one). Equal byte for
/// byte to `stackblur_reference` (radius 1..=254, any height >= 1); radius 0 copies; an image with
/// no pixels (width or height 0) is left as it is.
pub fn stackblur_fast_into(
    src: &[u8],
    width: usize,
    height: usize,
    radius: usize,
    threads: usize,
    table: &[u8],
    mid: &mut [u8],
    out: &mut [u8],
) {
    assert!(
        radius <= MAX_RADIUS
            && src.len() == width * height * 4
            && mid.len() == src.len()
            && out.len() == src.len()
    );
    // Width or height 0 panicked inside `chunks_mut(0)` or with an underflow in a worker thread
    // (BAD ACTOR S2-06); nothing to blur.
    if radius == 0 || src.is_empty() {
        out.copy_from_slice(src);
        return;
    }
    fast_rows_into(src, width, height, radius, threads, table, mid);
    fast_cols_into(mid, width, height, radius, threads, table, out);
}

/// The horizontal pass of `stackblur_fast_into` alone (`src` to `mid`), for `bench_cpu_passes`.
pub fn fast_rows_into(
    src: &[u8],
    width: usize,
    height: usize,
    radius: usize,
    threads: usize,
    table: &[u8],
    mid: &mut [u8],
) {
    assert!(width >= 1 && height >= 1 && (1..=MAX_RADIUS).contains(&radius));
    assert!(src.len() == width * height * 4 && mid.len() == src.len());
    let threads = threads.max(1);
    let band = height.div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        for (i, chunk) in mid.chunks_mut(band * width * 4).enumerate() {
            let first = i * band;
            let end = first + chunk.len() / (width * 4);
            scope.spawn(move || rows_pass(src, width, first, end, radius, table, chunk));
        }
    });
}

/// The vertical pass of `stackblur_fast_into` alone (`mid` to `out`), for `bench_cpu_passes`.
pub fn fast_cols_into(
    mid: &[u8],
    width: usize,
    height: usize,
    radius: usize,
    threads: usize,
    table: &[u8],
    out: &mut [u8],
) {
    assert!(width >= 1 && height >= 1 && (1..=MAX_RADIUS).contains(&radius));
    assert!(mid.len() == width * height * 4 && out.len() == mid.len());
    let threads = threads.max(1);
    let cband = width.div_ceil(threads).max(1);
    let shared = SharedOut(out.as_mut_ptr());
    let shared = &shared;
    std::thread::scope(|scope| {
        for c0 in (0..width).step_by(cband) {
            let c1 = (c0 + cband).min(width);
            scope.spawn(move || cols_pass(mid, width, height, c0, c1, radius, table, shared));
        }
    });
}

/// `stackblur_fast_into` into fresh buffers (a caller that needs a new image pays the first-touch
/// page faults of two images).
pub fn stackblur_fast(
    src: &[u8],
    width: usize,
    height: usize,
    radius: usize,
    threads: usize,
) -> Vec<u8> {
    let table = unpremul_table();
    let mut mid = vec![0u8; src.len()];
    let mut out = vec![0u8; src.len()];
    stackblur_fast_into(
        src, width, height, radius, threads, &table, &mut mid, &mut out,
    );
    out
}

// ------------------------------------------------------------------------------------ test images

/// The images of `std-preview/stackblur/tests/gen.mjs` (`fill`): kinds 0 noise, 1 noise with
/// transparent regions, 2 flat, 3 gradient, 4 one bright pixel; the LCG seeded from `id`.
pub fn gen_image(id: u32, w: usize, h: usize, kind: u32) -> Vec<u8> {
    let mut px = vec![0u8; w * h * 4];
    let mut seed = id.wrapping_mul(2_654_435_761).wrapping_add(12345);
    let mut rnd = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 24) as u8
    };
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 4;
            match kind {
                0 => {
                    for k in 0..4 {
                        px[i + k] = rnd();
                    }
                }
                1 => {
                    let a = if rnd() < 90 {
                        0
                    } else if rnd() < 128 {
                        255
                    } else {
                        rnd()
                    };
                    for k in 0..3 {
                        px[i + k] = rnd();
                    }
                    px[i + 3] = a;
                }
                2 => px[i..i + 4].copy_from_slice(&[200, 100, 50, 255]),
                3 => {
                    let r = (x * 255 / (w - 1).max(1)) as u8;
                    px[i] = r;
                    px[i + 1] = (y * 255 / (h - 1).max(1)) as u8;
                    px[i + 2] = 255 - r;
                    px[i + 3] = 255;
                }
                _ => {
                    let v = if x == w >> 1 && y == h >> 1 { 255 } else { 0 };
                    px[i..i + 4].copy_from_slice(&[v; 4]);
                }
            }
        }
    }
    px
}

/// `sum` of `gen.mjs`: `h = h * 31 + b` modulo 2^32.
pub fn checksum(px: &[u8]) -> u32 {
    px.iter()
        .fold(0u32, |h, &b| h.wrapping_mul(31).wrapping_add(u32::from(b)))
}
