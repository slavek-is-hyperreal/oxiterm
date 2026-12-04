//! Stage 8.3c slice 2 (round R2): StackBlur as a GPU compute kernel, exact to the byte against the
//! original (stackblur-canvas 3.0.1, `processImageDataRGBA`), and measured against a fair CPU.
//!
//! Layers, each checked against the one before:
//! 1. `stackblur_reference`: a literal port of the original (ring buffer, doubles, clamped
//!    stores). Checked against the nine shared R1 fixtures and the 110 generated cases of
//!    `std-preview/stackblur/tests/expected.txt` (checksums made by the original under node).
//! 2. `stackblur_direct` (the definition: triangular weights over clamped taps, O(r) per pixel),
//!    `stackblur_fast_into` (optimised multi-threaded CPU) and the WGSL kernel `stackblur.wgsl`,
//!    all compared with the reference over every radius 1..=254 and awkward shapes.
//! 3. `bench_stackblur_gpu_vs_cpu` (ignored, on demand): one-off and resident-chain timings.
//!
//! Contract (`std-preview/stackblur/README.md`): RGBA8, row-major, radius 1..=254, width >= 1,
//! height >= 2 for the original. Height 1 is out of contract there (the original reads past the
//! array and yields zeros); `direct`, `fast` and the GPU clamp instead, like every other edge.
//! Radius 0 leaves the image unchanged (the original's public entry points); above 254 is an error.
// Measurement and reference code: pedantic style lints (casts, names, line counts) are not wanted here.
#![allow(clippy::pedantic, clippy::needless_range_loop, clippy::too_many_arguments, clippy::type_complexity, clippy::chunks_exact_to_as_chunks)]

mod common;
mod stackblur_support;

use std::sync::Arc;
use std::time::Instant;

use oxiterm_gpu::{
    GpuContext, GpuContextOptions, GpuError, GpuTextureRegistry, RegistryLimits, TextureUse,
};
use stackblur_support::{
    checksum, fast_cols_into, fast_rows_into, gen_image, stackblur_dir, stackblur_direct,
    stackblur_fast, stackblur_fast_into, stackblur_reference, unpremul_exact, unpremul_table,
    MAX_RADIUS, MUL_TABLE, SHG_TABLE,
};

// ---------------------------------------------------------------------------- the GPU kernel host

const STACKBLUR_WGSL: &str = include_str!("stackblur.wgsl");
const WORKGROUP: u32 = 64;

/// One compiled pass (rows or columns, by uniform) plus the un-premultiply table.
struct StackBlurGpu {
    bgl: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
    table: wgpu::Buffer,
}

/// A prepared dispatch: bind group, uniforms and group counts for one source/destination pair.
struct Pass {
    bg: wgpu::BindGroup,
    _params: wgpu::Buffer,
    groups: (u32, u32),
}

/// Chunk length (pixels per invocation) used unless a test or the sweep says otherwise: long
/// enough that seeding the sums (2r + 2 reads) is a minor cost, short enough to fill the machine.
fn default_chunk(radius: usize) -> u32 {
    (4 * (radius as u32 + 1)).max(512)
}

/// WebGPU's guaranteed `maxComputeWorkgroupsPerDimension`.
const MAX_GROUPS: u32 = 65_535;

/// Effective chunk and workgroup counts for `lines` lines of `len` pixels. The chunk is clamped to
/// 1..=len (a chunk of 2^31 or more turned negative in the kernel and wrote nothing, BAD ACTOR
/// S2-01) and raised until `len / chunk` fits the 65535 groups limit.
fn dispatch_geometry(lines: u32, len: u32, chunk: u32) -> (u32, (u32, u32)) {
    assert!(lines >= 1 && len >= 1, "empty image");
    let chunk = chunk.clamp(1, len).max(len.div_ceil(MAX_GROUPS));
    let groups = (lines.div_ceil(WORKGROUP), len.div_ceil(chunk));
    assert!(groups.0 <= MAX_GROUPS && groups.1 <= MAX_GROUPS);
    (chunk, groups)
}

/// `Ok(None)`: radius 0, nothing to do. `Err`: radius above 254.
fn check_radius(radius: usize) -> Result<Option<(u32, u32)>, GpuError> {
    match radius {
        0 => Ok(None),
        1..=MAX_RADIUS => Ok(Some((MUL_TABLE[radius], SHG_TABLE[radius]))),
        _ => Err(GpuError::Unsupported(format!(
            "StackBlur radius {radius} is above 254"
        ))),
    }
}

impl StackBlurGpu {
    fn new(ctx: &GpuContext) -> Result<Self, GpuError> {
        ctx.with_error_scopes(|gpu| {
            let module = gpu.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("stackblur"),
                source: wgpu::ShaderSource::Wgsl(STACKBLUR_WGSL.into()),
            });
            let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty,
                count: None,
            };
            let bgl = gpu.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("stackblur-bgl"),
                entries: &[
                    entry(
                        0,
                        wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                    ),
                    entry(
                        1,
                        wgpu::BindingType::StorageTexture {
                            access: wgpu::StorageTextureAccess::WriteOnly,
                            format: wgpu::TextureFormat::Rgba8Unorm,
                            view_dimension: wgpu::TextureViewDimension::D2,
                        },
                    ),
                    entry(
                        2,
                        wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                    ),
                    entry(
                        3,
                        wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                    ),
                ],
            });
            let pl = gpu.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("stackblur-pl"),
                bind_group_layouts: &[Some(&bgl)],
                immediate_size: 0,
            });
            let pipeline = gpu.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("stackblur"),
                layout: Some(&pl),
                module: &module,
                entry_point: Some("main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            })?;
            let table = gpu.create_buffer(&wgpu::BufferDescriptor {
                label: Some("stackblur-unpremul"),
                size: 256 * 256,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            gpu.write_buffer(&table, 0, &unpremul_table());
            Ok(Self {
                bgl,
                pipeline,
                table,
            })
        })
    }

    /// Prepares one pass from `src` to `dst` (both `width x height`).
    fn pass(
        &self,
        ctx: &GpuContext,
        src: &wgpu::TextureView,
        dst: &wgpu::TextureView,
        (width, height): (u32, u32),
        radius: usize,
        vertical: bool,
        chunk: u32,
    ) -> Result<Pass, GpuError> {
        let (mul, shg) = check_radius(radius)?
            .ok_or_else(|| GpuError::Unsupported("radius 0 has no pass".into()))?;
        let (lines, len) = if vertical {
            (width, height)
        } else {
            (height, width)
        };
        let (chunk, groups) = dispatch_geometry(lines, len, chunk);
        let words = [radius as u32, mul, shg, u32::from(vertical), chunk, 0, 0, 0];
        self.pass_words(ctx, src, dst, words, groups)
    }

    /// A pass with the uniform words as given (the BAD ACTOR tests forge them).
    fn pass_words(
        &self,
        ctx: &GpuContext,
        src: &wgpu::TextureView,
        dst: &wgpu::TextureView,
        words: [u32; 8],
        groups: (u32, u32),
    ) -> Result<Pass, GpuError> {
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        ctx.with_error_scopes(|gpu| {
            let params = gpu.create_buffer(&wgpu::BufferDescriptor {
                label: Some("stackblur-params"),
                size: 32,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            gpu.write_buffer(&params, 0, &bytes);
            let bg = gpu.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("stackblur-bg"),
                layout: &self.bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(src),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(dst),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: params.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: self.table.as_entire_binding(),
                    },
                ],
            });
            Ok(Pass {
                bg,
                _params: params,
                groups,
            })
        })
    }

    fn record(&self, enc: &mut wgpu::CommandEncoder, pass: &Pass) {
        let mut cp = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("stackblur"),
            timestamp_writes: None,
        });
        cp.set_pipeline(&self.pipeline);
        cp.set_bind_group(0, &pass.bg, &[]);
        cp.dispatch_workgroups(pass.groups.0, pass.groups.1, 1);
    }
}

/// Three textures of one size and the four passes of a blur in each direction through them:
/// `a -> mid -> b` and `b -> mid -> a`. `a` is where the image is uploaded; a chain of `k` blurs
/// ends in `b` for odd `k` and in `a` for even `k` (all in one submit, no CPU involved).
struct ResidentBlur {
    ab: [Pass; 2],
    ba: [Pass; 2],
    ids: [oxiterm_gpu::TextureId; 3],
}

impl ResidentBlur {
    fn new(
        ctx: &GpuContext,
        reg: &GpuTextureRegistry,
        sb: &StackBlurGpu,
        size: (u32, u32),
        radius: usize,
        chunk: u32,
    ) -> Result<Self, GpuError> {
        // Textures are created only after the radius is known to be valid and are removed again
        // if a later step fails (BAD ACTOR S2-07).
        check_radius(radius)?
            .ok_or_else(|| GpuError::Unsupported("radius 0 has no pass".into()))?;
        let mut made = Vec::with_capacity(3);
        let built = (|| {
            for _ in 0..3 {
                made.push(reg.create(size.0, size.1, TextureUse::Storage)?);
            }
            let v = |i: usize| reg.view(made[i]).expect("registered");
            let (a, m, b) = (v(0), v(1), v(2));
            let c = chunk;
            Ok((
                [
                    sb.pass(ctx, &a, &m, size, radius, false, c)?,
                    sb.pass(ctx, &m, &b, size, radius, true, c)?,
                ],
                [
                    sb.pass(ctx, &b, &m, size, radius, false, c)?,
                    sb.pass(ctx, &m, &a, size, radius, true, c)?,
                ],
            ))
        })();
        match built {
            Ok((ab, ba)) => Ok(Self {
                ab,
                ba,
                ids: [made[0], made[1], made[2]],
            }),
            Err(e) => {
                for id in made {
                    reg.remove(id);
                }
                Err(e)
            }
        }
    }

    /// Records and submits `k` blurs back to back in one submit; does not wait. Returns the
    /// texture that holds the result.
    fn submit(
        &self,
        ctx: &GpuContext,
        sb: &StackBlurGpu,
        k: usize,
    ) -> Result<oxiterm_gpu::TextureId, GpuError> {
        ctx.with_error_scopes(|gpu| {
            let mut enc = gpu.create_command_encoder(Some("stackblur-chain"));
            for j in 0..k {
                for p in if j % 2 == 0 { &self.ab } else { &self.ba } {
                    sb.record(&mut enc, p);
                }
            }
            gpu.submit([enc.finish()]);
            Ok(())
        })?;
        Ok(self.ids[if k % 2 == 1 { 2 } else { 0 }])
    }

    fn remove(&self, reg: &GpuTextureRegistry) {
        for id in self.ids {
            assert!(reg.remove(id));
        }
    }
}

fn wait(ctx: &GpuContext) {
    ctx.with_error_scopes(|g| g.wait_idle()).unwrap();
}

/// A whole blur on the GPU: upload, `k` blurs, readback (what a caller without residency pays).
fn blur_gpu(
    ctx: &GpuContext,
    reg: &GpuTextureRegistry,
    sb: &StackBlurGpu,
    img: &[u8],
    size: (u32, u32),
    radius: usize,
    chunk: u32,
) -> Result<Vec<u8>, GpuError> {
    check_radius(radius)?;
    if radius == 0 {
        return Ok(img.to_vec());
    }
    let rb = ResidentBlur::new(ctx, reg, sb, size, radius, chunk)?;
    // Free the three textures on the error paths too (BAD ACTOR S2-07: an error leaked them, and
    // the registry of these tests holds 16).
    let out = (|| {
        reg.write_rgba8(rb.ids[0], img)?;
        let done = rb.submit(ctx, sb, 1)?;
        Ok(reg.read_rgba8(done)?.rgba().to_vec())
    })();
    rb.remove(reg);
    out
}

fn gpu_or_skip(label: &str) -> Option<(Arc<GpuContext>, GpuTextureRegistry, StackBlurGpu)> {
    let ctx = Arc::new(common::ctx_or_skip(
        label,
        GpuContext::new_negotiated(&GpuContextOptions::default()),
    )?);
    if ctx.tier() != oxiterm_gpu::ComputeTier::Compute {
        let why = format!("adapter {:?} gives no compute", ctx.adapter_info().name);
        if ctx
            .adapter_info()
            .name
            .to_ascii_lowercase()
            .contains("llvmpipe")
        {
            assert!(
                !common::gpu_required(),
                "{label}: lavapipe must negotiate Compute, but {why}"
            );
        }
        common::skip_or_fail(label, &why);
        return None;
    }
    let reg = GpuTextureRegistry::with_limits(
        Arc::clone(&ctx),
        RegistryLimits {
            max_textures: 16,
            max_bytes: 1 << 30,
            max_dim: 4096,
        },
    );
    let sb = StackBlurGpu::new(&ctx).unwrap();
    Some((ctx, reg, sb))
}

// ------------------------------------------------------------------------------------ test data

fn reference_blur(img: &[u8], w: usize, h: usize, r: usize) -> Vec<u8> {
    let mut v = img.to_vec();
    stackblur_reference(&mut v, w, h, r);
    v
}

/// (name, width, height, radius) of the nine shared fixtures, from `tests/fixtures/INDEX.txt`.
fn fixtures() -> Vec<(String, usize, usize, usize, Vec<u8>, Vec<u8>)> {
    let dir = stackblur_dir().join("tests/fixtures");
    let index = std::fs::read_to_string(dir.join("INDEX.txt")).unwrap();
    index
        .lines()
        .map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let (w, h, r) = (
                f[1].parse().unwrap(),
                f[2].parse().unwrap(),
                f[3].parse().unwrap(),
            );
            let read = |ext: &str| std::fs::read(dir.join(format!("{}.{ext}.rgba", f[0]))).unwrap();
            (f[0].to_string(), w, h, r, read("in"), read("out"))
        })
        .collect()
}

/// The 110 generated cases of `tests/expected.txt`: (id, w, h, radius, kind, in checksum, out
/// checksum, first eight output bytes).
fn expected_cases() -> Vec<(u32, usize, usize, usize, u32, u32, u32, Vec<u8>)> {
    let text = std::fs::read_to_string(stackblur_dir().join("tests/expected.txt")).unwrap();
    text.lines()
        .map(|l| {
            let f: Vec<&str> = l.split(' ').collect();
            let (w, h) = f[1].split_once('x').unwrap();
            (
                f[0].parse().unwrap(),
                w.parse().unwrap(),
                h.parse().unwrap(),
                f[2][1..].parse().unwrap(),
                f[3][1..].parse().unwrap(),
                f[4][2..].parse().unwrap(),
                f[5][3..].parse().unwrap(),
                f[6].split(',').map(|b| b.parse().unwrap()).collect(),
            )
        })
        .collect()
}

/// Shapes that stress the edges: width 1, height 2, odd sizes, radius larger than the image.
const SHAPES: [(usize, usize); 7] = [(1, 2), (1, 7), (2, 2), (9, 2), (13, 9), (17, 13), (31, 5)];

// -------------------------------------------------------------------------------------- tests

#[test]
fn tables_equal_the_original_and_never_wrap() {
    let src = std::fs::read_to_string(stackblur_dir().join("upstream/stackblur.mjs")).unwrap();
    let grab = |name: &str| -> Vec<u32> {
        let at =
            src.find(&format!("var {name} = [")).expect(name) + format!("var {name} = [").len();
        src[at..at + src[at..].find(']').unwrap()]
            .split(',')
            .map(|v| v.trim().parse().unwrap())
            .collect()
    };
    assert_eq!(grab("mulTable"), MUL_TABLE);
    assert_eq!(grab("shgTable"), SHG_TABLE);
    // The widest sum times MUL stays below 2^32 and its shifted value below 256, so the GPU's wrapping
    // u32 multiply equals the original's double multiply, and a, c fit the 256 x 256 table.
    for r in 1..=MAX_RADIUS {
        let widest = 255u64 * ((r as u64 + 1) * (r as u64 + 1)) * u64::from(MUL_TABLE[r]);
        assert!(widest < 1 << 32, "radius {r} wraps");
        assert!(widest >> SHG_TABLE[r] <= 255, "radius {r}: value above 255");
    }
}

#[test]
fn unpremultiply_table_is_the_double_expression_and_rounding_differs_from_the_exact_rational() {
    let t = unpremul_table();
    let mut ties = 0;
    let mut differ_from_rational = 0;
    for a in 0..256u32 {
        for c in 0..256u32 {
            assert_eq!(
                u32::from(t[(a * 256 + c) as usize]),
                u32::from(unpremul_exact(a, c))
            );
            if a > 0 {
                // Exact rational, round half to even: what a "mathematically correct" formula gives.
                let (num, den) = (u64::from(c) * 255, u64::from(a));
                let (q, rem) = (num / den, num % den);
                let rounded = if 2 * rem > den || (2 * rem == den && q % 2 == 1) {
                    q + 1
                } else {
                    q
                };
                if 2 * rem == den {
                    ties += 1;
                }
                if rounded.min(255) != u64::from(t[(a * 256 + c) as usize]) {
                    differ_from_rational += 1;
                }
            }
        }
    }
    eprintln!("un-premultiply: {ties} exact ties, {differ_from_rational} pairs where the f64 result differs from exact round-half-even");
    assert_eq!(unpremul_exact(0, 77), 0);
    assert!(
        differ_from_rational == 0 || ties > 0,
        "differences can only come from ties"
    );
}

#[test]
fn reference_equals_the_nine_shared_fixtures() {
    for (name, w, h, r, input, want) in fixtures() {
        assert_eq!(reference_blur(&input, w, h, r), want, "{name}");
    }
}

#[test]
fn reference_equals_the_original_on_the_110_generated_cases() {
    let cases = expected_cases();
    assert_eq!(cases.len(), 110);
    for (id, w, h, r, kind, before, after, first) in cases {
        let img = gen_image(id, w, h, kind);
        assert_eq!(
            checksum(&img),
            before,
            "case {id}: generated image differs from gen.mjs"
        );
        let out = reference_blur(&img, w, h, r);
        assert_eq!(checksum(&out), after, "case {id} {w}x{h} r{r} k{kind}");
        assert_eq!(&out[..8], &first[..], "case {id}");
    }
}

#[test]
fn direct_and_fast_cpu_equal_the_reference_on_every_radius_and_shape() {
    for &(w, h) in &SHAPES {
        for kind in [0, 1, 4] {
            let img = gen_image(7000 + (w * 31 + h) as u32, w, h, kind);
            for r in 1..=MAX_RADIUS {
                let want = if h >= 2 {
                    reference_blur(&img, w, h, r)
                } else {
                    stackblur_direct(&img, w, h, r)
                };
                assert_eq!(
                    stackblur_direct(&img, w, h, r),
                    want,
                    "direct {w}x{h} k{kind} r{r}"
                );
                for threads in [1, 3, 64] {
                    assert_eq!(
                        stackblur_fast(&img, w, h, r, threads),
                        want,
                        "fast {w}x{h} k{kind} r{r} threads {threads}"
                    );
                }
            }
        }
    }
}

#[test]
fn fast_cpu_equals_the_reference_on_larger_images_and_height_one() {
    for &(w, h, r) in &[
        (96usize, 70usize, 12usize),
        (200, 3, 40),
        (3, 200, 40),
        (64, 64, 254),
        (257, 129, 7),
    ] {
        let img = gen_image(9100 + r as u32, w, h, 1);
        let want = reference_blur(&img, w, h, r);
        for threads in [1, 4, 7] {
            assert_eq!(
                stackblur_fast(&img, w, h, r, threads),
                want,
                "{w}x{h} r{r} threads {threads}"
            );
        }
    }
    for w in [1usize, 5, 64] {
        let img = gen_image(9200 + w as u32, w, 1, 0);
        for r in [1, 3, 50, 254] {
            assert_eq!(
                stackblur_fast(&img, w, 1, r, 2),
                stackblur_direct(&img, w, 1, r),
                "{w}x1 r{r}"
            );
        }
    }
    let img = gen_image(5, 8, 8, 0);
    assert_eq!(
        stackblur_fast(&img, 8, 8, 0, 2),
        img,
        "radius 0 leaves the image unchanged"
    );
}

#[test]
fn gpu_equals_the_original_on_the_nine_fixtures_for_every_chunk_size() {
    let Some((ctx, reg, sb)) = gpu_or_skip("stackblur fixtures") else {
        return;
    };
    for (name, w, h, r, input, want) in fixtures() {
        for chunk in [1, 7, 64, default_chunk(r), 100_000] {
            let got = blur_gpu(&ctx, &reg, &sb, &input, (w as u32, h as u32), r, chunk).unwrap();
            assert_eq!(got, want, "{name} chunk {chunk}");
        }
    }
}

#[test]
fn gpu_equals_the_original_on_the_110_generated_cases() {
    let Some((ctx, reg, sb)) = gpu_or_skip("stackblur generated") else {
        return;
    };
    for (id, w, h, r, kind, _, after, _) in expected_cases() {
        let img = gen_image(id, w, h, kind);
        let got = blur_gpu(
            &ctx,
            &reg,
            &sb,
            &img,
            (w as u32, h as u32),
            r,
            default_chunk(r),
        )
        .unwrap();
        assert_eq!(checksum(&got), after, "case {id} {w}x{h} r{r} k{kind}");
        assert_eq!(got, reference_blur(&img, w, h, r), "case {id}");
    }
}

#[test]
fn gpu_equals_the_reference_on_every_radius_1_to_254_and_awkward_shapes() {
    let Some((ctx, reg, sb)) = gpu_or_skip("stackblur radii") else {
        return;
    };
    for &(w, h) in &SHAPES {
        for kind in [1, 0] {
            let img = gen_image(8000 + (w * 31 + h) as u32, w, h, kind);
            for r in 1..=MAX_RADIUS {
                let want = if h >= 2 {
                    reference_blur(&img, w, h, r)
                } else {
                    stackblur_direct(&img, w, h, r)
                };
                // chunk 7 makes several invocations share a line (seeding at every chunk start).
                let chunk = if r % 2 == 0 { 7 } else { default_chunk(r) };
                let got = blur_gpu(&ctx, &reg, &sb, &img, (w as u32, h as u32), r, chunk).unwrap();
                assert_eq!(got, want, "GPU {w}x{h} k{kind} r{r} chunk {chunk}");
            }
        }
    }
}

#[test]
fn gpu_height_one_and_radius_limits() {
    let Some((ctx, reg, sb)) = gpu_or_skip("stackblur limits") else {
        return;
    };
    // Out of the original's contract (it yields zeros): the GPU clamps like the CPU paths.
    for w in [1usize, 9, 70] {
        let img = gen_image(300 + w as u32, w, 1, 0);
        for r in [1, 4, 100, 254] {
            let got = blur_gpu(&ctx, &reg, &sb, &img, (w as u32, 1), r, 5).unwrap();
            assert_eq!(got, stackblur_direct(&img, w, 1, r), "{w}x1 r{r}");
        }
    }
    let img = gen_image(1, 4, 4, 0);
    assert_eq!(
        blur_gpu(&ctx, &reg, &sb, &img, (4, 4), 0, 8).unwrap(),
        img,
        "radius 0 leaves the image unchanged"
    );
    assert!(matches!(
        blur_gpu(&ctx, &reg, &sb, &img, (4, 4), 255, 8),
        Err(GpuError::Unsupported(_))
    ));
}

#[test]
fn gpu_chunk_sizes_agree_and_match_the_fast_cpu_on_a_bigger_image() {
    let Some((ctx, reg, sb)) = gpu_or_skip("stackblur chunks") else {
        return;
    };
    let (w, h) = (257usize, 131usize);
    let img = gen_image(4242, w, h, 1);
    for r in [3usize, 12, 48, 130] {
        let want = stackblur_fast(&img, w, h, r, 4);
        for chunk in [1u32, 5, 33, 128, 1000] {
            let got = blur_gpu(&ctx, &reg, &sb, &img, (w as u32, h as u32), r, chunk).unwrap();
            assert_eq!(got, want, "r{r} chunk {chunk}");
        }
    }
}

/// BAD ACTOR S2-01: a chunk of 2^31 or more became negative in the kernel's `i32(params.chunk)`, so
/// no pixel was written and the output kept whatever the texture held. Chunk 0 and chunks at and
/// past the line length are covered too.
#[test]
fn gpu_extreme_chunk_values_still_blur_every_pixel() {
    let Some((ctx, reg, sb)) = gpu_or_skip("stackblur chunk extremes") else {
        return;
    };
    let (w, h) = (13usize, 9usize);
    let img = gen_image(77, w, h, 1);
    for r in [1usize, 5, 40] {
        let want = reference_blur(&img, w, h, r);
        for chunk in [0u32, 8, 9, 13, 14, 1 << 31, (1 << 31) + 5, u32::MAX] {
            let got = blur_gpu(&ctx, &reg, &sb, &img, (w as u32, h as u32), r, chunk).unwrap();
            assert_eq!(got, want, "r{r} chunk {chunk}");
        }
    }
}

#[test]
fn dispatch_geometry_clamps_the_chunk_and_respects_the_group_limit() {
    assert_eq!(dispatch_geometry(1, 1, 0), (1, (1, 1)));
    assert_eq!(dispatch_geometry(13, 9, u32::MAX), (9, (1, 1)));
    assert_eq!(dispatch_geometry(13, 9, 1 << 31), (9, (1, 1)));
    assert_eq!(dispatch_geometry(65, 9, 2), (2, (2, 5)));
    // Not reachable through a texture today (2D textures stop at 16384 or less), but a line of
    // 200000 pixels with chunk 1 would ask for 200000 groups: the chunk grows instead.
    let (chunk, groups) = dispatch_geometry(4, 200_000, 1);
    assert_eq!(chunk, 4);
    assert!(groups.1 <= MAX_GROUPS && u64::from(groups.1) * u64::from(chunk) >= 200_000);
    for len in 1..300u32 {
        for chunk in [0, 1, 2, 7, len - 1, len, len + 1, u32::MAX] {
            let (c, (_, g)) = dispatch_geometry(1, len, chunk);
            assert!(
                (1..=len).contains(&c) && g == len.div_ceil(c),
                "len {len} chunk {chunk}"
            );
        }
    }
}

/// BAD ACTOR S2-02: the kernel trusted `params.radius`; a made-up radius of 10^9 made every
/// invocation seed its sums for 10^9 steps (a hang or a lost device). Now it is clamped to 254 in
/// the kernel. Run on lavapipe only: never feed made-up parameters to the display GPU.
#[test]
fn gpu_kernel_defends_itself_against_made_up_params() {
    let Some((ctx, reg, sb)) = gpu_or_skip("stackblur forged params") else {
        return;
    };
    if !ctx
        .adapter_info()
        .name
        .to_ascii_lowercase()
        .contains("llvmpipe")
    {
        eprintln!("SKIP forged params: only on lavapipe");
        return;
    }
    let (w, h) = (31usize, 5usize);
    let img = gen_image(4711, w, h, 1);
    let want = reference_blur(&img, w, h, MAX_RADIUS);
    let size = (w as u32, h as u32);
    let run = |words_h: [u32; 8], words_v: [u32; 8], groups_h: (u32, u32), groups_v: (u32, u32)| {
        let make = || reg.create(size.0, size.1, TextureUse::Storage).unwrap();
        let ids = [make(), make(), make()];
        let v = |i: usize| reg.view(ids[i]).unwrap();
        reg.write_rgba8(ids[0], &img).unwrap();
        let ph = sb
            .pass_words(&ctx, &v(0), &v(1), words_h, groups_h)
            .unwrap();
        let pv = sb
            .pass_words(&ctx, &v(1), &v(2), words_v, groups_v)
            .unwrap();
        ctx.with_error_scopes(|gpu| {
            let mut enc = gpu.create_command_encoder(Some("forged"));
            sb.record(&mut enc, &ph);
            sb.record(&mut enc, &pv);
            gpu.submit([enc.finish()]);
            Ok(())
        })
        .unwrap();
        let got = reg.read_rgba8(ids[2]).unwrap().rgba().to_vec();
        for id in ids {
            assert!(reg.remove(id));
        }
        got
    };
    let (mul, shg) = (MUL_TABLE[MAX_RADIUS], SHG_TABLE[MAX_RADIUS]);
    // Radius 10^9 with the multiplier of 254: clamped to 254, so it equals the radius-254 blur
    // (chunk 2^32 - 1 in the row pass and 0 in the column pass are clamped to the line and to 1).
    let t0 = Instant::now();
    let got = run(
        [1_000_000_000, mul, shg, 0, u32::MAX, 0, 0, 0],
        [1_000_000_000, mul, shg, 1, 0, 0, 0, 0],
        (1, 1),
        (1, 5),
    );
    assert_eq!(got, want, "forged radius");
    assert!(
        t0.elapsed().as_secs() < 30,
        "forged radius took {:?}",
        t0.elapsed()
    );
    // A shift of 40 and a multiplier of 2^32 - 1: garbage, but no fault and every index in range.
    let got = run(
        [7, u32::MAX, 40, 0, 3, 0, 0, 0],
        [7, u32::MAX, 40, 1, 3, 0, 0, 0],
        (1, 11),
        (1, 2),
    );
    assert_eq!(got.len(), img.len());
}

/// BAD ACTOR S2-03: the shapes above are fixed; this draws 200 random ones (seeded), with random
/// radius and chunk, for the GPU and the fast CPU against the reference.
#[test]
fn gpu_and_fast_cpu_equal_the_reference_on_random_shapes() {
    let Some((ctx, reg, sb)) = gpu_or_skip("stackblur random shapes") else {
        return;
    };
    let mut seed = 0x5eed_2026_u64;
    let mut rnd = |n: u64| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % n
    };
    for case in 0..200 {
        let w = 1 + rnd(80) as usize;
        let h = 1 + rnd(80) as usize;
        let r = 1 + rnd(MAX_RADIUS as u64) as usize;
        let kind = [0, 1, 4][rnd(3) as usize];
        let chunk = rnd(w.max(h) as u64 + 6) as u32;
        let threads = 1 + rnd(9) as usize;
        let img = gen_image(20_000 + case, w, h, kind);
        let want = if h >= 2 {
            reference_blur(&img, w, h, r)
        } else {
            stackblur_direct(&img, w, h, r)
        };
        let what = format!("case {case}: {w}x{h} r{r} k{kind} chunk {chunk} threads {threads}");
        assert_eq!(stackblur_fast(&img, w, h, r, threads), want, "fast {what}");
        let got = blur_gpu(&ctx, &reg, &sb, &img, (w as u32, h as u32), r, chunk).unwrap();
        assert_eq!(got, want, "GPU {what}");
    }
}

/// BAD ACTOR S2-04: every thread count 1..=64 (bands of columns that do not divide the width, more
/// threads than columns or rows, 1xN and Nx1).
#[test]
fn fast_cpu_equals_the_reference_for_every_thread_count_1_to_64() {
    for &(w, h, r) in &[
        (63usize, 5usize, 3usize),
        (65, 3, 9),
        (127, 2, 1),
        (1, 70, 20),
        (70, 1, 20),
        (5, 64, 254),
    ] {
        let img = gen_image(31_000 + (w * 7 + h) as u32, w, h, 1);
        let want = if h >= 2 {
            reference_blur(&img, w, h, r)
        } else {
            stackblur_direct(&img, w, h, r)
        };
        for threads in 0..=64 {
            assert_eq!(
                stackblur_fast(&img, w, h, r, threads),
                want,
                "{w}x{h} r{r} threads {threads}"
            );
        }
    }
}

/// BAD ACTOR S2-06: an image with no pixels panicked inside a worker thread.
#[test]
fn fast_cpu_accepts_an_empty_image() {
    for (w, h) in [(0usize, 0usize), (0, 5), (5, 0)] {
        for threads in [1, 4] {
            assert!(stackblur_fast(&[], w, h, 3, threads).is_empty());
        }
    }
}

/// BAD ACTOR S2-07: a failed blur (here: wrong input length) leaked its three textures, so the
/// sixth failure exhausted the registry of 16 and every later blur failed.
#[test]
fn gpu_failed_blurs_do_not_leak_textures() {
    let Some((ctx, reg, sb)) = gpu_or_skip("stackblur leak") else {
        return;
    };
    let img = gen_image(3, 8, 8, 0);
    for _ in 0..10 {
        assert!(blur_gpu(&ctx, &reg, &sb, &img[..12], (8, 8), 2, 4).is_err());
    }
    assert_eq!(
        blur_gpu(&ctx, &reg, &sb, &img, (8, 8), 2, 4).unwrap(),
        reference_blur(&img, 8, 8, 2)
    );
}

#[test]
fn resident_chain_equals_repeated_reference_blurs() {
    let Some((ctx, reg, sb)) = gpu_or_skip("stackblur chain") else {
        return;
    };
    let (w, h) = (64usize, 48usize);
    let img = gen_image(1002, w, h, 1);
    for r in [2usize, 9] {
        let rb =
            ResidentBlur::new(&ctx, &reg, &sb, (w as u32, h as u32), r, default_chunk(r)).unwrap();
        reg.write_rgba8(rb.ids[0], &img).unwrap();
        let mut want = img.clone();
        for k in 1..=5 {
            // Re-upload and run k blurs in one submit; compare with k reference blurs.
            reg.write_rgba8(rb.ids[0], &img).unwrap();
            stackblur_reference(&mut want, w, h, r);
            let done = rb.submit(&ctx, &sb, k).unwrap();
            let got = reg.read_rgba8(done).unwrap().rgba().to_vec();
            assert_eq!(got, want, "chain of {k} blurs, r{r}");
        }
        rb.remove(&reg);
    }
}

// ----------------------------------------------------------------------------------- measurement

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn ms(t0: Instant) -> f64 {
    t0.elapsed().as_secs_f64() * 1e3
}

/// Repeats `f` `runs` times after one warm-up and returns the median in ms.
fn time_median(runs: usize, mut f: impl FnMut()) -> f64 {
    f();
    median(
        (0..runs)
            .map(|_| {
                let t0 = Instant::now();
                f();
                ms(t0)
            })
            .collect(),
    )
}

/// On-demand measurement (not part of CI). Run, per adapter:
/// `cargo test --release -p oxiterm-gpu --test stackblur -- --ignored bench_stackblur --nocapture`
/// (the R7 260X headless: `VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/radeon_icd.json`; lavapipe:
/// the `lvp_icd.json`). Every GPU and CPU result is compared with the reference-checked fast CPU.
#[test]
#[ignore = "measurement; run on demand"]
#[allow(clippy::too_many_lines)]
fn bench_stackblur_gpu_vs_cpu() {
    let Some((ctx, reg, sb)) = gpu_or_skip("stackblur bench") else {
        return;
    };
    let info = ctx.adapter_info();
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    eprintln!(
        "adapter: {} ({:?}), {threads} CPU threads",
        info.name, info.backend
    );
    let table = unpremul_table();
    let sizes: Vec<(usize, usize)> = match std::env::var("OXI_BENCH_SIZES") {
        Ok(s) => s
            .split(',')
            .map(|p| {
                p.split_once('x')
                    .map(|(a, b)| (a.parse().unwrap(), b.parse().unwrap()))
                    .unwrap()
            })
            .collect(),
        Err(_) => vec![(512, 384), (2048, 1536), (4096, 4096)],
    };
    for &(w, h) in &sizes {
        let img = gen_image(1234, w, h, 1);
        let size = (w as u32, h as u32);
        for &r in &[4usize, 12, 48] {
            let runs = if w * h > 4_000_000 { 5 } else { 9 };
            let chunk = default_chunk(r);
            let rb = ResidentBlur::new(&ctx, &reg, &sb, size, r, chunk).unwrap();
            // ---- one-off GPU: upload (with flush), kernel (pipeline reused), readback
            let (mut t_up, mut t_k, mut t_down) = (Vec::new(), Vec::new(), Vec::new());
            let mut gpu_out = Vec::new();
            for run in 0..runs + 2 {
                let t0 = Instant::now();
                reg.write_rgba8(rb.ids[0], &img).unwrap();
                ctx.with_error_scopes(|g| {
                    g.submit(std::iter::empty());
                    g.wait_idle()
                })
                .unwrap();
                let up = ms(t0);
                let t0 = Instant::now();
                let done = rb.submit(&ctx, &sb, 1).unwrap();
                wait(&ctx);
                let k = ms(t0);
                let t0 = Instant::now();
                let frame = reg.read_rgba8(done).unwrap();
                let down = ms(t0);
                if run >= 2 {
                    t_up.push(up);
                    t_k.push(k);
                    t_down.push(down);
                }
                gpu_out = frame.rgba().to_vec();
            }
            let (up, k1, down) = (median(t_up), median(t_k), median(t_down));
            // ---- CPU: optimised (fresh buffers, reused buffers) on 1 and all threads
            let want = stackblur_fast(&img, w, h, r, threads);
            assert_eq!(gpu_out, want, "GPU differs from the CPU at {w}x{h} r{r}");
            let (mut mid, mut out) = (vec![0u8; img.len()], vec![0u8; img.len()]);
            let fresh_all = time_median(runs, || {
                std::hint::black_box(stackblur_fast(&img, w, h, r, threads));
            });
            let warm_one = time_median(runs, || {
                stackblur_fast_into(&img, w, h, r, 1, &table, &mut mid, &mut out)
            });
            let warm_all = time_median(runs, || {
                stackblur_fast_into(&img, w, h, r, threads, &table, &mut mid, &mut out)
            });
            assert_eq!(out, want, "fast CPU differs from itself");
            let plain = if w * h <= 512 * 384 {
                Some(time_median(3, || {
                    let mut v = img.clone();
                    stackblur_reference(&mut v, w, h, r);
                    std::hint::black_box(v);
                }))
            } else {
                None
            };
            eprintln!(
                "ONEOFF {w}x{h} r{r}: GPU upload {up:.2} kernel {k1:.2} readback {down:.2} total {:.2} ms | CPU optimised {threads} threads {warm_all:.2} (fresh buffers {fresh_all:.2}), 1 thread {warm_one:.2} | plain reference 1 thread {}",
                up + k1 + down,
                plain.map_or("n/a".to_string(), |p| format!("{p:.1} ms"))
            );
            // ---- resident chain: upload once, k blurs in one submit, readback once
            for &k in &[1usize, 4, 16] {
                let (mut t_chain, mut t_total) = (Vec::new(), Vec::new());
                let mut chain_out = Vec::new();
                for run in 0..runs.min(5) + 1 {
                    let t0 = Instant::now();
                    reg.write_rgba8(rb.ids[0], &img).unwrap();
                    ctx.with_error_scopes(|g| {
                        g.submit(std::iter::empty());
                        g.wait_idle()
                    })
                    .unwrap();
                    let up = ms(t0);
                    let t1 = Instant::now();
                    let done = rb.submit(&ctx, &sb, k).unwrap();
                    wait(&ctx);
                    let kern = ms(t1);
                    let t2 = Instant::now();
                    let frame = reg.read_rgba8(done).unwrap();
                    let dn = ms(t2);
                    if run >= 1 {
                        t_chain.push(kern);
                        t_total.push(up + kern + dn);
                    }
                    chain_out = frame.rgba().to_vec();
                }
                let (gpu_kernels, gpu_total) = (median(t_chain), median(t_total));
                // CPU chain: k blurs with two reused ping-pong buffers
                let mut cur = img.clone();
                let mut cpu_chain = Vec::new();
                for run in 0..runs.min(3) + 1 {
                    cur.copy_from_slice(&img);
                    let t0 = Instant::now();
                    for _ in 0..k {
                        stackblur_fast_into(&cur, w, h, r, threads, &table, &mut mid, &mut out);
                        std::mem::swap(&mut cur, &mut out);
                    }
                    if run >= 1 {
                        cpu_chain.push(ms(t0));
                    }
                }
                assert_eq!(
                    cur, chain_out,
                    "chain of {k}: GPU differs from the CPU at {w}x{h} r{r}"
                );
                let cpu_one = median(cpu_chain);
                eprintln!(
                    "CHAIN {w}x{h} r{r} k{k}: GPU kernels {gpu_kernels:.2} ms, GPU total with one upload + one readback {gpu_total:.2} ms | CPU optimised {threads} threads {cpu_one:.2} ms | CPU/GPU total {:.2}x, CPU/GPU kernels only {:.2}x",
                    cpu_one / gpu_total,
                    cpu_one / gpu_kernels
                );
            }
            rb.remove(&reg);
        }
    }
    // ---- chunk length sweep (2048x1536 / the first size, r12 and r48)
    let (w, h) = sizes[sizes.len().min(2) - 1];
    let img = gen_image(1234, w, h, 1);
    for &r in &[12usize, 48] {
        let mut line = format!("CHUNK {w}x{h} r{r} (kernel ms, pure dispatch):");
        for &chunk in &[16u32, 32, 64, 128, 256, 512, 1024, 100_000] {
            let rb = ResidentBlur::new(&ctx, &reg, &sb, (w as u32, h as u32), r, chunk).unwrap();
            reg.write_rgba8(rb.ids[0], &img).unwrap();
            let t = time_median(5, || {
                rb.submit(&ctx, &sb, 1).unwrap();
                wait(&ctx);
            });
            rb.remove(&reg);
            line.push_str(&format!(" {chunk}: {t:.2}"));
        }
        eprintln!("{line}");
    }
}

/// On-demand (not CI): the two passes of the optimised CPU blur timed separately, to see whether
/// the row pass (a clamped load per tap, a scalar update per row) dominates. Needs no GPU.
/// `OXI_BENCH_SIZES=2048x1536 cargo test --release -p oxiterm-gpu --test stackblur -- --ignored bench_cpu_passes --nocapture`
#[test]
#[ignore = "measurement; run on demand"]
fn bench_cpu_passes() {
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let sizes: Vec<(usize, usize)> = match std::env::var("OXI_BENCH_SIZES") {
        Ok(s) => s
            .split(',')
            .map(|p| {
                p.split_once('x')
                    .map(|(a, b)| (a.parse().unwrap(), b.parse().unwrap()))
                    .unwrap()
            })
            .collect(),
        Err(_) => vec![(512, 384), (2048, 1536), (4096, 4096)],
    };
    let table = unpremul_table();
    for &(w, h) in &sizes {
        let img = gen_image(1234, w, h, 1);
        let (mut mid, mut out) = (vec![0u8; img.len()], vec![0u8; img.len()]);
        for &r in &[4usize, 12, 48] {
            let runs = if w * h > 4_000_000 { 5 } else { 9 };
            for t in [1, threads] {
                let rows = time_median(runs, || {
                    fast_rows_into(&img, w, h, r, t, &table, &mut mid);
                });
                let cols = time_median(runs, || {
                    fast_cols_into(&mid, w, h, r, t, &table, &mut out);
                });
                assert_eq!(
                    out,
                    stackblur_fast(&img, w, h, r, t),
                    "passes differ from the whole"
                );
                let mpx = (w * h) as f64 / 1e6;
                eprintln!(
                    "CPU PASSES {w}x{h} r{r} {t} threads: rows {rows:.2} ms ({:.1} ns/px), columns {cols:.2} ms ({:.1} ns/px)",
                    rows / mpx,
                    cols / mpx
                );
            }
        }
    }
}
