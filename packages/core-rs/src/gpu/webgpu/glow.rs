//! A single compute pass for small monochrome text glows. Keep storage
//! usage off render attachments so they retain fast clears and compression.
use super::*;

const MAX_JOBS: usize = 4;
const MAX_GLYPHS: usize = 16;
const MAX_WIDTH: u32 = 224;
const MAX_HEIGHT: u32 = 88;
const TILE_WIDTH: u32 = 16;
const TILE_HEIGHT: u32 = 24;
const MAX_TILES: u32 = MAX_WIDTH.div_ceil(TILE_WIDTH) * MAX_HEIGHT.div_ceil(TILE_HEIGHT);
pub(super) const MAX_BYTES: u64 = MAX_JOBS as u64 * (MAX_TILES as u64 * REGION_BYTES + MAX_GLYPHS as u64 * QUAD_BYTES);

pub(super) const SIZE: wgpu::Extent3d = wgpu::Extent3d { width: 512, height: 256, depth_or_array_layers: 1 };

pub(super) fn target(device: &wgpu::Device) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("glow atlas"),
            size: SIZE,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2),
        })
        .create_view(&Default::default())
}

/// Bound work per tile and the kernel radius in glow.wgsl.
pub(super) fn fits(regions: &[BlurInput], used: (u32, u32)) -> bool {
    used.0 <= SIZE.width
        && used.1 <= SIZE.height
        && regions.iter().all(|r| {
            let region = r.region;
            region.params[0] <= 2. && region.rect[2] <= MAX_WIDTH as f32 && region.rect[3] <= MAX_HEIGHT as f32
        })
}

/// The shader composites a scalar mask with a single linear ramp per
/// glyph. Leave sampled weight blends and all other effects to quad.wgsl.
fn monochrome(glyphs: &[Quad]) -> bool {
    !glyphs.is_empty()
        && glyphs.len() <= MAX_GLYPHS
        && glyphs.iter().all(|q| {
            q.plain_mask()
                && q.wave[1] == 0.
                && q.lit[..3].iter().all(|&v| v <= q.lit[3])
                && q.unlit == [0.; 4]
                && q.lit == glyphs[0].lit
                && q.rect[2] > 0.
                && q.rect[3] > 0.
        })
}

impl Gpu {
    pub(crate) fn compact_glows<'a>(&self, mut jobs: impl Iterator<Item = &'a [Quad]>) -> bool {
        let mut count = 0;
        self.context.as_ref().is_some_and(|c| c.glow.is_some())
            && jobs.all(|job| {
                count += 1;
                count <= MAX_JOBS && monochrome(job)
            })
            && count > 0
    }
}

#[cfg(not(feature = "webgl"))]
pub(super) const SHADER: &str = include_str!(concat!(env!("OUT_DIR"), "/glow.wgsl"));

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
                wgpu::BindingResource::TextureView(self.glow_view.as_ref().unwrap()),
                self.palette.as_entire_binding(),
            ],
        );
        self.bindings.glow = Some((stream.capacity, group));
    }
}

/// Give each workgroup a tile to filter. A long job and a tall job no
/// longer make each other dispatch empty rows and columns. The glyph list
/// is shared by every tile of a job. Offsets count vec4s in glow.wgsl.
pub(super) fn pack(upload: &mut Vec<u8>, jobs: &[Quad], regions: &[BlurInput], dirty: &[usize], hdr: bool) -> u32 {
    let grid = |i: usize| {
        let [_, _, w, h] = regions[i].region.rect;
        ((w as u32).div_ceil(TILE_WIDTH), (h as u32).div_ceil(TILE_HEIGHT))
    };
    let tiles: u32 = dirty
        .iter()
        .map(|&i| {
            let (cols, rows) = grid(i);
            cols * rows
        })
        .sum();
    let mut offset = tiles * (REGION_BYTES as u32 / 16);
    for &i in dirty {
        let (cols, rows) = grid(i);
        debug_assert!(cols <= 16);
        let job = &regions[i];
        let mut header = job.region;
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
    for &i in dirty {
        upload.extend_from_slice(as_bytes(&jobs[regions[i].quads.clone()]));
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
        jobs[3].rect[0] = 300.;
        let mut data = Vec::new();
        assert_eq!(pack(&mut data, &jobs, &regions, &[0, 2], false), 8);
        let mut want = Vec::<u8>::new();
        for tile in [0., 1., 2., 3., 4.] {
            want.extend_from_slice(as_bytes(&[BlurRegion { params: [1., 16., 2., tile], ..regions[0].region }]));
        }
        for tile in [0., 16., 32.] {
            want.extend_from_slice(as_bytes(&[BlurRegion { params: [1., 28., 1., tile], ..regions[2].region }]));
        }
        want.extend_from_slice(as_bytes(&[jobs[0], jobs[1], jobs[3]]));
        assert_eq!(data, want);
    }

    #[test]
    fn complex_effects_stay_on_the_render_path() {
        assert!(monochrome(&[glyph(); MAX_GLYPHS]));
        assert!(!monochrome(&[glyph(); MAX_GLYPHS + 1]));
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
        gpu.resize(110., 43., 1.);
        let mask = gpu.upload_line(Pixels::Rgba(vec![255; 40 * 32 * 4], 40, 32)).unwrap();
        let mut jobs = [glyph(); 3];
        jobs[1].rect[0] += 1.;
        jobs[2].rect[0] += 55.;
        mask.place(&mut jobs);
        if !gpu.compact_glows([&jobs[..2], &jobs[2..]].into_iter()) {
            assert!(gpu.context.as_ref().unwrap().glow.is_none());
            return;
        }
        let regions = [0., 55.].map(|x| BlurInput {
            upload: mask.upload,
            quads: if x == 0. { 0..2 } else { 2..3 },
            region: BlurRegion { rect: [x, 0., 55., 43.], params: [1.75, 0., 0., 0.] },
        });
        let canvas = [0., 55.].map(|x| Quad {
            rect: [x, 0., 55., 43.],
            uv: [x + 1., 1., x + 54., 42.],
            wave: [0., 0., Quad::BLURRED, 0.],
            ..Default::default()
        });
        let mut draw = |jobs: &[Quad], compact| {
            gpu.draw(&canvas, jobs, &regions, (110, 43), compact);
            gpu.readback().unwrap()
        };
        let initial = draw(&jobs, true);
        assert!(initial.iter().any(|&p| p != 0));
        jobs[2].ramp[2] -= 0.4;
        let partial = draw(&jobs, true);
        assert!(initial != partial);
        for (old, new) in initial.as_chunks::<440>().0.iter().zip(partial.as_chunks::<440>().0) {
            assert_eq!(&old[..220], &new[..220]);
        }
        // The same input must be redrawn when switching targets. Compare
        // at the same mip level, allowing one step for intermediate rounding.
        gpu.draw(&canvas, &jobs, &regions, (110, 43), false);
        assert!(!gpu.context.as_ref().unwrap().tiled);
        let reference = gpu.readback().unwrap();
        let max_delta = reference.iter().zip(&partial).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(max_delta <= 1, "largest channel difference was {max_delta}");
        gpu.draw(&canvas, &jobs, &regions, (1024, 256), false);
        assert!(gpu.compact_glows([&jobs[..2], &jobs[2..]].into_iter()));
        gpu.draw(&canvas, &jobs, &regions, (110, 43), true);
        assert!(gpu.context.as_ref().unwrap().tiled);
        assert!(gpu.readback().unwrap() == partial);

        // Keep the same two visible quads in the first job, with the
        // second in the last column-mask bit and transparent ones between.
        let mut dense = [jobs[0]; MAX_GLYPHS + 1];
        for item in &mut dense[1..MAX_GLYPHS - 1] {
            item.ramp = [0.; 4];
        }
        dense[MAX_GLYPHS - 1] = jobs[1];
        dense[MAX_GLYPHS] = jobs[2];
        let mut regions = regions;
        regions[0].quads = 0..MAX_GLYPHS;
        regions[1].quads = MAX_GLYPHS..MAX_GLYPHS + 1;
        gpu.draw(&canvas, &dense, &regions, (110, 43), true);
        assert!(gpu.context.as_ref().unwrap().tiled);
        assert!(gpu.readback().unwrap() == partial);
    }
}
