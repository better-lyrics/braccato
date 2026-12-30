//! Native artwork and decoded video backgrounds, with no browser runtime.
//!
//! Use the device and queue from [crate::offscreen::Renderer::device_queue].
//! Call [Renderer::set_artwork] for a new cover or [Renderer::set_video_frame]
//! for each decoded frame. Call [Renderer::render] on each display tick, even
//! between video frames. Sample [Renderer::texture] underneath the lyrics.
//! All textures and command submissions stay on the same device.
//!
//! Inputs and output contain **encoded sRGB** values in unorm textures. An
//! sRGB view would apply an additional conversion. Times are milliseconds
//! from one monotonic host clock. The host decides how to obtain the beat.

mod blur;
mod frame;

use frame::{Settings, State};
use wgpu::util::DeviceExt;
use wgpu::{BindingResource as Resource, TextureUsages as Usage};

/// Fixed rendering settings. The host controls frame cadence by calling render.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub blur_passes: u32,
    pub warp: f64,
    pub speed: f64,
    pub saturation: f64,
    pub brightness: f64,
    pub dither: f64,
    /// Fractional zoom at full beat strength.
    pub beat_zoom: f64,
    pub beat_speed: f64,
    pub attack: f64,
    pub release: f64,
    pub transition_ms: f64,
    pub video_response_ms: f64,
    pub dim_strength: f64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            blur_passes: 8,
            warp: 1.,
            speed: 1.,
            saturation: 1.5,
            brightness: 0.5,
            dither: 0.008,
            beat_zoom: 0.02,
            beat_speed: 4.,
            attack: 0.5,
            release: 0.12,
            transition_ms: 1000.,
            video_response_ms: 250.,
            dim_strength: 0.3,
        }
    }
}

impl From<Options> for Settings {
    fn from(o: Options) -> Self {
        Self {
            passes: o.blur_passes.min(40) as usize,
            warp: o.warp.clamp(0., 1.),
            speed: o.speed.clamp(0., 4.),
            saturation: o.saturation.clamp(0., 3.),
            brightness: o.brightness.clamp(0., 1.),
            dither: o.dither.clamp(0., 0.1),
            beat_zoom: o.beat_zoom.clamp(0., 0.1),
            beat_speed: o.beat_speed.clamp(1., 8.),
            attack: o.attack.clamp(0.01, 1.),
            release: o.release.clamp(0.01, 1.),
            transition: o.transition_ms.clamp(0., 5000.),
            response: o.video_response_ms.clamp(0., 2000.),
            strength: o.dim_strength.clamp(0., 1.),
            interval: 100.,
            dim_ms: 150.,
            grid: 32.,
            width: 208.,
            height: 117.,
            stability: 0.15,
            scene_cut: true,
            media_response: 100.,
            ..Default::default()
        }
    }
}

/// Display timing independent of media playback position.
#[derive(Default, Clone, Copy, Debug)]
pub struct Tick {
    pub now_ms: f64,
    /// Normalized pulse from zero to one, or None to disable beat response.
    pub beat: Option<f64>,
    /// Optional zoom pulse independent of the speed pulse. Defaults to beat.
    pub zoom: Option<f64>,
    pub paused: bool,
    pub reduced_motion: bool,
}

struct Step {
    pipe: wgpu::ComputePipeline,
    group: wgpu::BindGroup,
    x: u32,
    y: u32,
}

impl Step {
    fn run(&self, pass: &mut wgpu::ComputePass<'_>) {
        pass.set_pipeline(&self.pipe);
        pass.set_bind_group(0, &self.group, &[]);
        pass.dispatch_workgroups(self.x, self.y, 1);
    }
}

fn bind(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, resources: &[(u32, Resource<'_>)]) -> wgpu::BindGroup {
    let entries: Vec<_> = resources
        .iter()
        .map(|(binding, resource)| wgpu::BindGroupEntry { binding: *binding, resource: resource.clone() })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout, entries: &entries })
}

fn view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&Default::default())
}

struct Input {
    texture: wgpu::Texture,
    video: bool,
    groups: [wgpu::BindGroup; 2],
}

/// Persistent native background resources. The host may keep sampling the last
/// output when the animation is paused or no decoded frame has arrived.
pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    state: State,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
    analysis: wgpu::Buffer,
    maps: [wgpu::TextureView; 2],
    raw: wgpu::TextureView,
    artwork: wgpu::ComputePipeline,
    video: wgpu::ComputePipeline,
    analyze: [Step; 3],
    warp: Step,
    tint: [Step; 2],
    across: Step,
    down: Step,
    output: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
    target: wgpu::Texture,
    input: Option<Input>,
    published: bool,
    still: bool,
}

impl Renderer {
    /// Requires compute and filterable RGBA16 float textures, as provided by
    /// native WebGPU-compatible devices. The queue must belong to this device.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        options: Options,
    ) -> Result<Self, String> {
        let target = target(device, width, height)?;
        let c = Settings::from(options);
        let (w, h) = (c.width as u32, c.height as u32);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Braccato background"),
            source: wgpu::ShaderSource::Wgsl(include_str!(concat!(env!("OUT_DIR"), "/background-native.wgsl")).into()),
        });
        let pipeline = |name: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: None,
                module: &module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let texture = |width, height| {
            view(&device.create_texture(&wgpu::TextureDescriptor {
                label: Some("background working texture"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: Usage::STORAGE_BINDING | Usage::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            }))
        };
        let buffer = |size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage, mapped_at_creation: false })
        };
        let params = buffer(144, wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST);
        let analysis = buffer(
            224,
            wgpu::BufferUsages::UNIFORM
                | wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
        );
        let kernel = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("background blur"),
            contents: bytemuck::cast_slice(&blur::kernel(c.passes)),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let (cells, size) = blur::dimensions(c.passes);
        let (cells, size) = (cells as u32, size as u32);
        let maps = [texture(w, h), texture(w, h)];
        let raw = texture(w, h);
        let shifts = texture(40, 40);
        let tinted = texture(cells, cells);
        let horizontal = texture(size, cells);
        let blurred = texture(size, size);
        let step = |pipe: &wgpu::ComputePipeline, resources: &[(u32, Resource<'_>)], x: u32, y: u32| Step {
            group: bind(device, &pipe.get_bind_group_layout(0), resources),
            pipe: pipe.clone(),
            x: x.div_ceil(8),
            y: y.div_ceil(8),
        };
        let analyze = pipeline("analyze");
        let analyze = [&maps[0], &maps[1], &raw].map(|src| {
            step(
                &analyze,
                &[
                    (0, Resource::Sampler(&sampler)),
                    (1, Resource::TextureView(src)),
                    (2, params.as_entire_binding()),
                    (5, analysis.as_entire_binding()),
                ],
                1,
                1,
            )
        });
        let warp = step(
            &pipeline("displace"),
            &[(2, params.as_entire_binding()), (8, Resource::TextureView(&shifts))],
            40,
            40,
        );
        let tint = pipeline("tint");
        let tint = maps.each_ref().map(|src| {
            step(
                &tint,
                &[
                    (0, Resource::Sampler(&sampler)),
                    (1, Resource::TextureView(src)),
                    (7, kernel.as_entire_binding()),
                    (8, Resource::TextureView(&tinted)),
                ],
                cells,
                cells,
            )
        });
        let gather = |name, src: &wgpu::TextureView, dst: &wgpu::TextureView, y| {
            step(
                &pipeline(name),
                &[(1, Resource::TextureView(src)), (7, kernel.as_entire_binding()), (8, Resource::TextureView(dst))],
                size,
                y,
            )
        };
        let across = gather("across", &tinted, &horizontal, cells);
        let down = gather("down", &horizontal, &blurred, size);
        let output = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("background output"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("cover"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("output"),
                compilation_options: Default::default(),
                targets: &[Some(target.format().into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let group = bind(
            device,
            &output.get_bind_group_layout(0),
            &[
                (0, Resource::Sampler(&sampler)),
                (1, Resource::TextureView(&blurred)),
                (2, params.as_entire_binding()),
                (6, analysis.as_entire_binding()),
                (10, Resource::TextureView(&shifts)),
            ],
        );
        Ok(Self {
            device: device.clone(),
            queue: queue.clone(),
            state: State::new(c, true, false),
            sampler,
            params,
            analysis,
            maps,
            raw,
            artwork: pipeline("artwork"),
            video: pipeline("video"),
            analyze,
            warp,
            tint,
            across,
            down,
            output,
            group,
            target,
            input: None,
            published: false,
            still: false,
        })
    }

    /// Change the output size without dropping source or animation history.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), String> {
        if (width, height) != (self.target.width(), self.target.height()) {
            self.target = target(&self.device, width, height)?;
            self.state.resize();
        }
        Ok(())
    }

    /// Supply a new cover. Its texture is retained while the transition runs.
    pub fn set_artwork(&mut self, texture: &wgpu::Texture) -> Result<(), String> {
        self.input(texture, false)
    }

    /// Supply the latest decoded video frame. Reusing the same GPU texture
    /// after updating its pixels also works and reuses both bind groups.
    pub fn set_video_frame(&mut self, texture: &wgpu::Texture) -> Result<(), String> {
        self.input(texture, true)
    }

    fn input(&mut self, texture: &wgpu::Texture, video: bool) -> Result<(), String> {
        if !matches!(texture.format(), wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm)
            || !texture.usage().contains(Usage::TEXTURE_BINDING)
            || texture.sample_count() != 1
            || texture.dimension() != wgpu::TextureDimension::D2
            || texture.depth_or_array_layers() != 1
        {
            return Err("Expected a sampleable 2D RGBA8 or BGRA8 unorm texture".into());
        }
        let same = self.input.as_ref().is_some_and(|old| old.video == video);
        if !video || !same {
            self.state.source(video, true, true);
            self.published = false;
        } else {
            self.state.mark();
        }
        if same && self.input.as_ref().is_some_and(|old| old.texture == *texture) {
            return Ok(());
        }
        let src = view(texture);
        let pipe = if video { &self.video } else { &self.artwork };
        let groups = std::array::from_fn(|i| {
            let mut bindings = vec![
                (0, Resource::Sampler(&self.sampler)),
                (if video { 4 } else { 1 }, Resource::TextureView(&src)),
                (2, self.params.as_entire_binding()),
                (3, Resource::TextureView(&self.maps[1 - i])),
                (8, Resource::TextureView(&self.maps[i])),
            ];
            if video {
                bindings.push((9, Resource::TextureView(&self.raw)));
            }
            bind(&self.device, &pipe.get_bind_group_layout(0), &bindings)
        });
        self.input = Some(Input { texture: texture.clone(), video, groups });
        Ok(())
    }

    /// Drop history on a seek or a new video.
    pub fn invalidate(&mut self) {
        self.state.invalidate();
        self.published = false;
    }

    /// Submit a frame, returning whether the output texture was repainted.
    pub fn render(&mut self, tick: Tick) -> bool {
        let Some(input) = &self.input else {
            return false;
        };
        let still = tick.paused || tick.reduced_motion;
        if self.still != still {
            self.state.wake();
            self.still = still;
        }
        let (frame, _) = self.state.draw(
            false,
            tick.now_ms,
            still,
            tick.reduced_motion,
            tick.beat.or(tick.zoom).map(|_| frame::Beat {
                speed: tick.beat.unwrap_or_default(),
                zoom: tick.zoom.or(tick.beat).unwrap_or_default(),
            }),
            false,
            true,
            false,
            false,
            self.published,
            self.target.width() as f64,
            self.target.height() as f64,
        );
        let Some(f) = frame else {
            return false;
        };
        self.queue.write_buffer(&self.params, 0, bytemuck::cast_slice(&f.params));
        let mut encoder = self.device.create_command_encoder(&Default::default());
        if f.reset {
            encoder.clear_buffer(&self.analysis, 0, None);
        }
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            if f.capture {
                pass.set_pipeline(if input.video { &self.video } else { &self.artwork });
                pass.set_bind_group(0, &input.groups[f.index], &[]);
                pass.dispatch_workgroups(
                    (self.state.config.width as u32).div_ceil(8),
                    (self.state.config.height as u32).div_ceil(8),
                    1,
                );
            }
            if f.analyze {
                self.analyze[if input.video { 2 } else { f.index }].run(&mut pass);
            }
            if f.present {
                self.warp.run(&mut pass);
            }
            if f.blur {
                self.tint[f.index].run(&mut pass);
                self.across.run(&mut pass);
                self.down.run(&mut pass);
            }
        }
        if f.present {
            let out = view(&self.target);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &out,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.output);
            pass.set_bind_group(0, &self.group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.published |= f.publish;
        self.queue.submit([encoder.finish()]);
        f.present
    }

    /// RGBA8 unorm texture, usable as a sampled texture or copy source.
    pub fn texture(&self) -> &wgpu::Texture {
        &self.target
    }

    /// The first 48 bytes hold the three palette swatches (three vec4f).
    pub fn palette(&self) -> Option<&wgpu::Buffer> {
        self.published.then_some(&self.analysis)
    }

    /// Has the host already advanced the background to this timestamp?
    pub fn drawn(&self, now_ms: f64) -> bool {
        self.state.drawn(now_ms)
    }
}

fn target(device: &wgpu::Device, width: u32, height: u32) -> Result<wgpu::Texture, String> {
    let limit = device.limits().max_texture_dimension_2d;
    if width == 0 || height == 0 || width > limit || height > limit {
        return Err("Invalid background dimensions".into());
    }
    Ok(device.create_texture(&wgpu::TextureDescriptor {
        label: Some("background output"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: Usage::RENDER_ATTACHMENT | Usage::TEXTURE_BINDING | Usage::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a native wgpu adapter"]
    fn native_artwork_and_decoded_video() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .unwrap();
        let source = |pixel: [u8; 4]| {
            device.create_texture_with_data(
                &queue,
                &wgpu::TextureDescriptor {
                    label: None,
                    size: wgpu::Extent3d { width: 16, height: 16, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: Usage::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &pixel.repeat(256),
            )
        };
        let read = |r: &Renderer| {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 256,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                r.texture().as_image_copy(),
                wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: Default::default() },
                wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            );
            queue.submit([encoder.finish()]);
            buffer.slice(..).map_async(wgpu::MapMode::Read, |result| result.unwrap());
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let bytes = buffer.slice(..).get_mapped_range().unwrap();
            [bytes[0], bytes[1], bytes[2], bytes[3]]
        };
        let mut r = Renderer::new(&device, &queue, 97, 61, Options::default()).unwrap();
        let red = source([255, 0, 0, 255]);
        let blue = source([0, 0, 255, 255]);
        assert!(!r.render(Tick::default()));
        r.set_artwork(&red).unwrap();
        assert!(r.render(Tick::default()));
        let pixel = read(&r);
        assert!(pixel[0] > 100 && pixel[2] < 10 && pixel[3] == 255, "{pixel:?}");
        assert!(r.palette().is_some());
        r.set_video_frame(&blue).unwrap();
        assert!(r.render(Tick { now_ms: 50., beat: Some(1.), ..Default::default() }));
        let pixel = read(&r);
        assert!(pixel[0] > 100, "the fade begins on the old cover");
        for i in 1..=21 {
            r.render(Tick { now_ms: 50. + 50. * i as f64, ..Default::default() });
        }
        let pixel = read(&r);
        assert!(pixel[2] > 100 && pixel[0] < 10, "{pixel:?}");
        r.set_video_frame(&blue).unwrap();
        r.resize(120, 80).unwrap();
        assert!(r.render(Tick { now_ms: 1150., paused: true, ..Default::default() }));
        assert_eq!(r.texture().width(), 120);
        assert!(read(&r)[2] > 100);
    }
}
