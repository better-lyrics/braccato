//! A single compute pass for small monochrome text glows. Keep storage usage
//! off render attachments so they retain fast clears and compression: the
//! glows have a texture of their own, which the canvas reads while no other
//! blur is on screen. Otherwise the ones that changed are copied to the atlas.
use super::*;

pub(super) const MAX_JOBS: usize = 4;
const MAX_GLYPHS: usize = 16;
const MAX_WIDTH: u32 = 224;
const MAX_HEIGHT: u32 = 88;
const TILE_WIDTH: u32 = 16;
const MAX_TILES: u32 = MAX_WIDTH.div_ceil(TILE_WIDTH) * MAX_HEIGHT.div_ceil(tile_height(3.));
pub(super) const MAX_BYTES: u64 = MAX_JOBS as u64 * (MAX_TILES as u64 * REGION_BYTES + MAX_GLYPHS as u64 * QUAD_BYTES);

pub(super) const SIZE: wgpu::Extent3d = wgpu::Extent3d { width: 512, height: 256, depth_or_array_layers: 1 };
// Copied glows are written side by side, two to a row.
const _: () = assert!(2 * MAX_WIDTH <= SIZE.width && (MAX_JOBS as u32).div_ceil(2) * MAX_HEIGHT <= SIZE.height);

pub(super) struct Target {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
}

pub(super) fn target(device: &wgpu::Device) -> Target {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("glow atlas"),
        size: SIZE,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2),
    });
    let view = texture.create_view(&Default::default());
    Target { texture, view }
}

/// A wider kernel leaves room for fewer rows in glow.wgsl's workgroup memory.
const fn tile_height(sigma: f32) -> u32 {
    if sigma > 2. {
        21
    } else {
        24
    }
}

/// Whether the shader can draw all these regions. If one needs the render
/// passes, the others cost next to nothing in the same passes.
pub(super) fn fits(regions: &[BlurInput], jobs: &[Quad], mut picked: impl ExactSizeIterator<Item = usize>) -> bool {
    picked.len() <= MAX_JOBS
        && picked.all(|i| {
            let BlurRegion { rect, params } = regions[i].region;
            // The kernel's reach in glow.wgsl, then the work per job.
            params[0] <= 3.
                && rect[2] <= MAX_WIDTH as f32
                && rect[3] <= MAX_HEIGHT as f32
                && monochrome(&jobs[regions[i].quads.clone()])
        })
}

/// The colour of the strongest glyph, which glow.wgsl applies to the whole job.
fn ink(glyphs: &[Quad]) -> [f32; 4] {
    glyphs.iter().map(|q| q.lit).max_by(|a, b| a[3].total_cmp(&b[3])).unwrap_or_default()
}

/// How much of `ink` a glyph shows.
fn strength(glyph: &Quad, ink: [f32; 4]) -> f32 {
    if ink[3] > 0. {
        glyph.lit[3] / ink[3]
    } else {
        1.
    }
}

/// The shader composites a scalar mask with a single linear ramp and a
/// strength per glyph. Letters can fade one by one, but not change hue.
/// Leave sampled weight blends and all other effects to quad.wgsl.
fn monochrome(glyphs: &[Quad]) -> bool {
    let ink = ink(glyphs);
    !glyphs.is_empty()
        && glyphs.len() <= MAX_GLYPHS
        && glyphs.iter().all(|q| {
            let strength = strength(q, ink);
            q.plain_mask()
                && q.wave[1] == 0.
                && q.lit[..3].iter().all(|&v| v <= q.lit[3])
                && q.lit.iter().zip(ink).all(|(&v, full)| (v - full * strength).abs() <= 1. / 4096.)
                && q.unlit == [0.; 4]
                && q.rect[2] > 0.
                && q.rect[3] > 0.
        })
}

impl Gpu {
    /// Whether every job of the frame can use the coarser grid of compact glows.
    pub(crate) fn compact_glows<'a>(&self, mut jobs: impl Iterator<Item = &'a [Quad]>) -> bool {
        let mut count = 0;
        self.context.as_ref().is_some_and(|c| c.glow.is_some())
            && jobs.all(|job| {
                count += 1;
                count <= MAX_JOBS && monochrome(job) && job.iter().all(|q| q.lit == job[0].lit)
            })
            && count > 0
    }
}

#[cfg(not(feature = "webgl"))]
pub(super) const SHADER: &str = include_str!(concat!(env!("OUT_DIR"), "/glow.wgsl"));

/// The shader for frames with only compact glows. The options they don't use
/// cost the UHD 630 time even when no tile takes them.
#[cfg(any(all(target_arch = "wasm32", not(feature = "webgl")), test))]
pub(super) fn plain(shader: &str) -> String {
    shader.replacen("const MAX_HALO = 9u;", "const MAX_HALO = 6u;", 1)
}

#[cfg(not(feature = "webgl"))]
pub(super) fn pipeline(device: &wgpu::Device, shader: &str) -> wgpu::ComputePipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("glow"),
        source: wgpu::ShaderSource::Wgsl(shader.into()),
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("glow"),
        layout: None,
        module: &module,
        entry_point: Some("cs_main"),
        compilation_options: Default::default(),
        cache: None,
    })
}

impl Context {
    pub(super) fn bind_glow(&mut self) {
        let stream = &self.instances;
        // Pages and atlas changes reset all bindings. Growing the stream
        // only invalidates this one, which reads the first few KiB.
        if self.bindings.glow.as_ref().is_some_and(|(size, _)| *size == stream.capacity) {
            return;
        }
        let group = Self::bind_group(
            &self.device,
            "glow",
            &self.glow.as_ref().unwrap().get_bind_group_layout(0),
            [
                wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &stream.buffer,
                    offset: 0,
                    size: wgpu::BufferSize::new(MAX_BYTES),
                }),
                wgpu::BindingResource::TextureView(&self.pages.as_ref().unwrap().view),
                wgpu::BindingResource::Sampler(&self.line_sampler),
                wgpu::BindingResource::TextureView(&self.glow_target.as_ref().unwrap().view),
                self.palette.as_entire_binding(),
            ],
        );
        self.bindings.glow = Some((stream.capacity, group));
    }
}

/// Where a GPU draws a quad: it moves the corners to a grid of 1/256 texel.
/// The render passes draw the same glows beside blurs that don't fit here, so
/// a texel at the edge of a letter must belong to it here if it does there.
fn on_grid([x, y, w, h]: [f32; 4]) -> [f32; 4] {
    let snap = |v: f32| (v * 256.).round() / 256.;
    let (left, top) = (snap(x), snap(y));
    [left, top, snap(x + w) - left, snap(y + h) - top]
}

/// Where the shader writes the glows that changed.
#[derive(Clone, Copy)]
pub(super) enum Place {
    /// At the coordinates the canvas reads them from. Plain if all regions
    /// of the frame are compact glows that the shader's smaller version draws.
    Shown { plain: bool },
    /// Side by side, for `copies` to move into the blur atlas.
    Copied,
}

/// The corner of the `n`th copied glow.
fn slot(n: usize) -> [u32; 2] {
    [n as u32 % 2 * MAX_WIDTH, n as u32 / 2 * MAX_HEIGHT]
}

/// The corners a copied glow moves from and to, then its size.
pub(super) fn copies<'a>(list: &'a mut [[u32; 6]; MAX_JOBS], regions: &[BlurInput], dirty: &[usize]) -> &'a [[u32; 6]] {
    for (n, (copy, &i)) in list.iter_mut().zip(dirty).enumerate() {
        let ([from_x, from_y], [x, y, w, h]) = (slot(n), regions[i].region.rect.map(|v| v as u32));
        *copy = [from_x, from_y, x, y, w, h];
    }
    &list[..dirty.len()]
}

pub(super) fn corner(texture: &wgpu::Texture, x: u32, y: u32) -> wgpu::TexelCopyTextureInfo<'_> {
    wgpu::TexelCopyTextureInfo { origin: wgpu::Origin3d { x, y, z: 0 }, ..texture.as_image_copy() }
}

/// Give each workgroup a tile to filter. A long job and a tall job no
/// longer make each other dispatch empty rows and columns. The glyph list
/// is shared by every tile of a job. Offsets count vec4s in glow.wgsl.
pub(super) fn pack(
    upload: &mut Vec<u8>,
    jobs: &[Quad],
    regions: &[BlurInput],
    dirty: &[usize],
    hdr: bool,
    place: Place,
) -> u32 {
    // The render passes hardly ever draw these, so there is nothing to match.
    let plain = matches!(place, Place::Shown { plain: true });
    // Whole texels, so a shifted glow gets the same samples.
    let shift = |n: usize, i: usize| {
        let ([x, y], [to_x, to_y, ..]) = (slot(n), regions[i].region.rect);
        match place {
            Place::Shown { .. } => [0.; 2],
            Place::Copied => [x as f32 - to_x, y as f32 - to_y],
        }
    };
    let grid = |i: usize| {
        let BlurRegion { rect: [_, _, w, h], params } = regions[i].region;
        ((w as u32).div_ceil(TILE_WIDTH), (h as u32).div_ceil(tile_height(params[0])))
    };
    let tiles: u32 = dirty
        .iter()
        .map(|&i| {
            let (cols, rows) = grid(i);
            cols * rows
        })
        .sum();
    let mut offset = tiles * (REGION_BYTES as u32 / 16);
    for (n, &i) in dirty.iter().enumerate() {
        let (cols, rows) = grid(i);
        let [dx, dy] = shift(n, i);
        debug_assert!(cols <= 16);
        let job = &regions[i];
        let mut header = job.region;
        header.rect[0] += dx;
        header.rect[1] += dy;
        let count = job.quads.len() as u32;
        header.params[1] = offset as f32;
        header.params[2] = count as f32;
        for y in 0..rows {
            for x in 0..cols {
                // Low byte holds the tile. Bit 8 selects extended ink before blur.
                header.params[3] = (x | (y << 4) | (u32::from(hdr) << 8)) as f32;
                upload.extend_from_slice(as_bytes(&[header]));
            }
        }
        offset += count * (QUAD_BYTES as u32 / 16);
    }
    for (n, &i) in dirty.iter().enumerate() {
        let [dx, dy] = shift(n, i);
        let glyphs = &jobs[regions[i].quads.clone()];
        let ink = ink(glyphs);
        for glyph in glyphs {
            let [x, y, w, h] = if plain { glyph.rect } else { on_grid(glyph.rect) };
            // A plain mask leaves the ramp's last value unused.
            let ramp = [glyph.ramp[0], glyph.ramp[1], glyph.ramp[2], strength(glyph, ink)];
            upload.extend_from_slice(as_bytes(&[Quad { ramp, lit: ink, rect: [x + dx, y + dy, w, h], ..*glyph }]));
        }
    }
    debug_assert!(upload.len() as u64 <= MAX_BYTES);
    tiles
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyph() -> Quad {
        Quad {
            rect: [8., 7., 38., 29.],
            uv: [1., 1., 39., 30.],
            wave: [0., 0., 5., 0.],
            lit: [0.2, 0.45, 0.6, 0.65],
            ramp: [0.03, 0., -0.1, 0.],
            ..Default::default()
        }
    }

    #[test]
    fn dissimilar_glows_share_sources_without_dispatching_the_bounding_grid() {
        let job = |rect, quads| BlurInput { upload: 1, quads, region: BlurRegion { rect, params: [1., 0., 0., 0.] } };
        let regions = [
            job([0., 0., 65., 22.], 0..2),
            job([70., 0., MAX_WIDTH as f32, MAX_HEIGHT as f32], 2..3),
            job([300., 0., 14., 49.], 3..4),
        ];
        let mut jobs = [glyph(); 4];
        jobs[1].lit = jobs[1].lit.map(|v| v * 0.5);
        jobs[3].rect[0] = 300.;
        let mut data = Vec::new();
        assert_eq!(pack(&mut data, &jobs, &regions, &[0, 2], false, Place::Shown { plain: true }), 8);
        let mut want = Vec::<u8>::new();
        for tile in [0., 1., 2., 3., 4.] {
            want.extend_from_slice(as_bytes(&[BlurRegion { params: [1., 16., 2., tile], ..regions[0].region }]));
        }
        for tile in [0., 16., 32.] {
            want.extend_from_slice(as_bytes(&[BlurRegion { params: [1., 28., 1., tile], ..regions[2].region }]));
        }
        // The faded glyph shares the job's colour.
        let ink = |strength| Quad { ramp: [0.03, 0., -0.1, strength], ..glyph() };
        want.extend_from_slice(as_bytes(&[ink(1.), ink(0.5), Quad { rect: jobs[3].rect, ..ink(1.) }]));
        assert_eq!(data, want);
    }

    #[test]
    fn compact_glows_get_a_smaller_shader() {
        assert_ne!(plain(SHADER), SHADER);
    }

    #[test]
    fn complex_effects_stay_on_the_render_path() {
        assert!(monochrome(&[glyph(); MAX_GLYPHS]));
        assert!(!monochrome(&[glyph(); MAX_GLYPHS + 1]));
        assert!(monochrome(&[glyph(), Quad { lit: glyph().lit.map(|v| v * 0.3), ..glyph() }]));
        for other in [
            Quad { wave: [0.5, 0., 5., 0.], ..glyph() },
            Quad { lit: [0.3; 4], ..glyph() },
            Quad { ramp: [0.03, 0., -0.1, 1.], ..glyph() },
            Quad { unlit: [0.2; 4], ..glyph() },
            Quad { wave: [0., 0., 2., 0.], ..glyph() },
        ] {
            assert!(!monochrome(&[glyph(), other]));
        }
    }

    #[test]
    #[ignore = "requires a native wgpu adapter"]
    fn tiled_glows_match_separable_passes_across_tile_edges_and_partial_updates() {
        let mut gpu = pollster::block_on(Gpu::offscreen()).unwrap();
        if gpu.context.as_ref().unwrap().glow.is_none() {
            return;
        }
        gpu.resize(110., 43., 1.);
        let pixels = (0..40 * 32).flat_map(|i| [(i * i / 7 % 256) as u8; 4]).collect();
        let mask = gpu.upload_line(Pixels::Rgba(pixels, 40, 32)).unwrap();
        let mut jobs = [glyph(); 3];
        // A hair past a texel's centre, which the render passes still cover.
        jobs[1].rect[0] = 9.501;
        jobs[1].lit = jobs[1].lit.map(|v| v * 0.6);
        jobs[2].rect[0] += 55.;
        mask.place(&mut jobs);
        let canvas = [0., 55.].map(|x| Quad {
            rect: [x, 0., 55., 43.],
            uv: [x + 1., 1., x + 54., 42.],
            wave: [0., 0., Quad::BLURRED, 0.],
            ..Default::default()
        });
        // Both kernel sizes, from a mip level and filtered in the shader.
        for (sigma, level, compact) in [(1.75, 0., false), (1.75, -4., false), (2.9, 0., true), (2.9, -2., false)] {
            let mut jobs = jobs;
            jobs.iter_mut().for_each(|q| q.wave[3] = level);
            let regions = [0., 55.].map(|x| BlurInput {
                upload: mask.upload,
                quads: if x == 0. { 0..2 } else { 2..3 },
                region: BlurRegion { rect: [x, 0., 55., 43.], params: [sigma, 0., 0., 0.] },
            });
            // Draws what changed since the last call and returns which regions did.
            // For a reference, draws everything with the render passes and caches nothing.
            let mut draw = |jobs: &[Quad], regions: &[BlurInput], reference: bool| {
                let context = gpu.context.as_mut().unwrap();
                let mut compute = None;
                if reference {
                    compute = context.glow.take();
                    context.blur_cache = BlurCache::default();
                    gpu.changed = true;
                }
                gpu.draw(&canvas, jobs, regions, (165, 43), compact);
                assert_eq!(gpu.context.as_ref().unwrap().tiled, regions.len() == 2 && !reference);
                let pixels = gpu.readback().unwrap();
                let context = gpu.context.as_mut().unwrap();
                let dirty = context.blur_cache.dirty.clone();
                if reference {
                    context.glow = compute;
                    context.blur_cache = BlurCache::default();
                }
                (pixels, dirty)
            };
            let same = |a: &[u8], b: &[u8]| {
                let most = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                assert!(most <= 1, "sigma {sigma}, level {level}: largest channel difference was {most}");
            };
            assert!(fits(&regions, &jobs, 0..2));
            let (initial, _) = draw(&jobs, &regions, false);
            assert!(initial.iter().any(|&p| p != 0));
            jobs[2].ramp[2] -= 0.4;
            let (partial, dirty) = draw(&jobs, &regions, false);
            assert_eq!(dirty, [1]);
            assert!(initial != partial);
            for (old, new) in initial.as_chunks::<440>().0.iter().zip(partial.as_chunks::<440>().0) {
                assert_eq!(&old[..220], &new[..220]);
            }
            same(&draw(&jobs, &regions, true).0, &partial);

            // Keep the same two visible quads in the first job, with the
            // second in the last column-mask bit and transparent ones between.
            let mut dense = [jobs[0]; MAX_GLYPHS + 1];
            for item in &mut dense[1..MAX_GLYPHS - 1] {
                item.ramp = [0.; 4];
            }
            dense[MAX_GLYPHS - 1] = jobs[1];
            dense[MAX_GLYPHS] = jobs[2];
            let mut wide = regions.clone();
            wide[0].quads = 0..MAX_GLYPHS;
            wide[1].quads = MAX_GLYPHS..MAX_GLYPHS + 1;
            assert!(fits(&wide, &dense, 0..2));
            assert!(draw(&dense, &wide, false).0 == partial);

            // Beside a blur that needs the render passes, which the canvas
            // doesn't show here, the glows are copied into its atlas.
            let regions = [0., 55., 110.].map(|x| BlurInput {
                region: BlurRegion { rect: [x, 0., 55., 43.], ..regions[0].region },
                quads: if x == 0. { 0..2 } else { (x / 55.) as usize + 1..(x / 55.) as usize + 2 },
                ..regions[0].clone()
            });
            let mut jobs = [jobs[0], jobs[1], jobs[2], Quad { unlit: [0.1; 4], ..jobs[0] }];
            jobs[3].rect[0] += 110.;
            assert!(!fits(&regions, &jobs, 0..3));
            assert_eq!(draw(&jobs, &regions, false).1, [0, 1, 2]);
            jobs[1].ramp[2] += 0.2;
            jobs[2].ramp[2] += 0.2;
            let (beside, dirty) = draw(&jobs, &regions, false);
            assert_eq!(dirty, [0, 1]);
            same(&draw(&jobs, &regions, true).0, &beside);
            // Without that blur, the canvas reads the glows directly again.
            let (alone, dirty) = draw(&jobs[..3], &regions[..2], false);
            assert_eq!(dirty, [0, 1]);
            same(&beside, &alone);
        }
    }
}
