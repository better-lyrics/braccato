//! Every pipeline, and what they are made from.
//!
//! Chrome compiles a pipeline made with the plain calls on the GPU process's main thread, used or
//! not, and the next frame waits for it. wgpu has no other calls, so `js/pipelines.js` lets it
//! describe its pipelines, compiles them together with the asynchronous calls and hands them back.
//! Both encoders of a frame draw with them.
use super::*;

#[cfg(all(target_arch = "wasm32", not(feature = "webgl")))]
mod browser {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen(raw_module = "../js/pipelines.js")]
    extern "C" {
        /// Calls `describe` at once, and never again.
        pub fn compile(
            device: &JsValue,
            memory: &JsValue,
            palette: &JsValue,
            previous: Option<&JsValue>,
            describe: &mut dyn FnMut(),
        ) -> js_sys::Promise;
        pub fn adopt(programs: &JsValue, make: &mut dyn FnMut());
        pub fn change(programs: &JsValue, make: &mut dyn FnMut()) -> JsValue;
    }
}

/// What the pipelines depend on besides the device, all of it from the theme.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Variant {
    /// Its colours that are relative to a video's, as statements for the shaders.
    pub ink: String,
    /// It can turn or skew letters.
    pub affine: bool,
}

#[derive(Clone)]
pub(super) struct Pipelines {
    pub variant: Variant,
    /// Quads onto the canvas, only text onto the canvas, and quads into the atlas.
    pub quads: [wgpu::RenderPipeline; 3],
    /// Blurring regions one way, and clearing them.
    pub blurs: [wgpu::RenderPipeline; 2],
    /// Small glows in one compute pass, where that can write their format: any of them, then only
    /// compact ones (`glow::plain`).
    pub glow: Option<[wgpu::ComputePipeline; 2]>,
    /// For pages of one weight and of three. The song has a say in which, so both are kept.
    pub pages: [PagePipelines; 2],
    /// All of them for `js/commands.js`.
    #[cfg(all(target_arch = "wasm32", not(feature = "webgl")))]
    pub programs: wasm_bindgen::JsValue,
}

/// The shaders a theme changes, the quads' and the two for glows, once they are needed.
pub(super) type Shaders = [std::cell::OnceCell<wgpu::ShaderModule>; 3];

#[cfg(not(feature = "webgl"))]
type Source = str;
#[cfg(feature = "webgl")]
type Source = [u8];

/// `ink` specializes the shader once per set of relative colours. Ordinary themes use the original
/// static shaders. Neither path adds a pass or a per-frame upload.
fn module(device: &wgpu::Device, label: &str, source: &Source, _ink: &str) -> wgpu::ShaderModule {
    #[cfg(not(feature = "webgl"))]
    let source = wgpu::ShaderSource::Wgsl(if _ink.is_empty() {
        source.to_owned().into()
    } else {
        (source.replace("// relative video", _ink) + include_str!("../../shaders/color.wgsl")).into()
    });
    #[cfg(feature = "webgl")]
    let source = wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(postcard::from_bytes(source).unwrap()));
    device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source })
}

/// What pipelines are made from, whatever the variant.
pub(super) struct Parts {
    device: wgpu::Device,
    canvas: wgpu::TextureFormat,
    atlas: wgpu::TextureFormat,
    /// Whether a compute pass can write the small glows.
    #[cfg_attr(feature = "webgl", expect(dead_code))]
    compute: bool,
    pub quad_layout: wgpu::BindGroupLayout,
    pub blur_layout: wgpu::BindGroupLayout,
    glyph_layout: wgpu::BindGroupLayout,
    blur: wgpu::ShaderModule,
    glyphs: wgpu::ShaderModule,
    pages: wgpu::ShaderModule,
}

struct Spec<'a> {
    label: &'static str,
    layout: Option<&'a wgpu::BindGroupLayout>,
    module: &'a wgpu::ShaderModule,
    vertex: &'static str,
    fragment: &'static str,
    /// The bytes and attributes of an instance, if it has any.
    instances: Option<(u64, &'a [wgpu::VertexAttribute])>,
    strip: bool,
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
}

impl Parts {
    pub fn new(device: &wgpu::Device, canvas: wgpu::TextureFormat, atlas: wgpu::TextureFormat, compute: bool) -> Parts {
        let texture = |binding: u32, view_dimension| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension,
                multisampled: false,
            },
            count: None,
        };
        // The text vertex shader normalizes texel coordinates at each corner.
        let quad_texture = |binding, dimension| wgpu::BindGroupLayoutEntry {
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ..texture(binding, dimension)
        };
        let sampler = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let uniform = |binding: u32, visibility, bytes| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(bytes),
            },
            count: None,
        };
        let globals = uniform(0, wgpu::ShaderStages::VERTEX_FRAGMENT, GLOBALS_BYTES);
        let layout = |label, entries: &[_]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
        };
        Parts {
            device: device.clone(),
            canvas,
            atlas,
            compute,
            quad_layout: layout(
                "quad",
                &[
                    globals,
                    quad_texture(1, wgpu::TextureViewDimension::D2Array),
                    sampler(2),
                    quad_texture(3, wgpu::TextureViewDimension::D2),
                    sampler(4),
                    uniform(5, wgpu::ShaderStages::VERTEX, 48),
                ],
            ),
            blur_layout: layout("blur", &[globals, texture(1, wgpu::TextureViewDimension::D2), sampler(2)]),
            glyph_layout: layout(
                "glyph edges",
                &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: if cfg!(feature = "webgl") {
                        wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Uint,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        }
                    } else {
                        wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        }
                    },
                    count: None,
                }],
            ),
            blur: module(device, "blur", BLUR_SHADER, ""),
            glyphs: module(device, "glyphs", GLYPH_SHADER, ""),
            pages: module(device, "pages", PAGES_SHADER, ""),
        }
    }

    fn pipeline(&self, spec: Spec) -> wgpu::RenderPipeline {
        let layout = spec.layout.map(|group| {
            self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(spec.label),
                bind_group_layouts: &[Some(group)],
                immediate_size: 0,
            })
        });
        let buffers = spec.instances.map(|(array_stride, attributes)| {
            Some(wgpu::VertexBufferLayout { array_stride, step_mode: wgpu::VertexStepMode::Instance, attributes })
        });
        self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(spec.label),
            layout: layout.as_ref(),
            vertex: wgpu::VertexState {
                module: spec.module,
                entry_point: Some(spec.vertex),
                compilation_options: Default::default(),
                buffers: buffers.as_slice(),
            },
            primitive: wgpu::PrimitiveState {
                topology: if spec.strip {
                    wgpu::PrimitiveTopology::TriangleStrip
                } else {
                    wgpu::PrimitiveTopology::TriangleList
                },
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: spec.module,
                entry_point: Some(spec.fragment),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: spec.format,
                    blend: spec.blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    }

    /// Onto the canvas, only text onto the canvas (or `text`), and into the atlas.
    fn quads(
        &self,
        module: &wgpu::ShaderModule,
        affine: bool,
        text: Option<&wgpu::RenderPipeline>,
    ) -> [wgpu::RenderPipeline; 3] {
        const QUAD: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
            1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4
        ];
        let vertex = if affine { "vs_affine" } else { "vs_main" };
        [
            ("quads onto the canvas", self.canvas, vertex, "fs_main"),
            ("text onto the canvas", self.canvas, "vs_text", "fs_text"),
            ("quads into the atlas", self.atlas, vertex, "fs_main"),
        ]
        .map(|(label, format, vertex, fragment)| match text {
            Some(text) if fragment == "fs_text" => text.clone(),
            _ => self.pipeline(Spec {
                label,
                layout: Some(&self.quad_layout),
                module,
                vertex,
                fragment,
                instances: Some((QUAD_BYTES, &QUAD)),
                strip: true,
                format,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            }),
        })
    }

    /// Across or down, and clearing regions.
    fn blurs(&self) -> [wgpu::RenderPipeline; 2] {
        const REGION: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![1 => Float32x4, 2 => Float32x4];
        [("blur", "fs_main"), ("clear blur regions", "fs_clear")].map(|(label, fragment)| {
            self.pipeline(Spec {
                label,
                layout: Some(&self.blur_layout),
                module: &self.blur,
                vertex: "vs_main",
                fragment,
                instances: Some((REGION_BYTES, &REGION)),
                strip: true,
                format: self.atlas,
                blend: None,
            })
        })
    }

    fn pages(&self) -> [PagePipelines; 2] {
        // Coverage is additive, including across overlapping glyphs. Use
        // source alpha as the destination factor so a draw can also
        // clear a cell or replace a single glyph in place.
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::SrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        [
            ("glyph masks", "a line's mip levels", wgpu::TextureFormat::R8Unorm),
            ("weighted glyph masks", "a line's weighted mip levels", wgpu::TextureFormat::Rgba8Unorm),
        ]
        .map(|(glyphs, downsample, format)| PagePipelines {
            format,
            glyphs: self.pipeline(Spec {
                label: glyphs,
                layout: Some(&self.glyph_layout),
                module: &self.glyphs,
                vertex: "vs_main",
                fragment: "fs_main",
                instances: None,
                strip: true,
                format,
                blend: Some(wgpu::BlendState { color: add, alpha: add }),
            }),
            downsample: self.pipeline(Spec {
                label: downsample,
                layout: None,
                module: &self.pages,
                vertex: "vs_main",
                fragment: "fs_downsample",
                instances: None,
                strip: false,
                format,
                blend: None,
            }),
        })
    }

    /// The pipelines for `variant`, with those of `old` that it does not change. In a browser with
    /// WebGPU this is for `compile` and `change`.
    pub fn make(&self, variant: &Variant, old: Option<&Pipelines>, shaders: &Shaders) -> Pipelines {
        let inked = old.filter(|old| old.variant.ink == variant.ink);
        Pipelines {
            quads: inked.filter(|old| old.variant.affine == variant.affine).map_or_else(
                || {
                    let shader = || module(&self.device, "quad", QUAD_SHADER, &variant.ink);
                    self.quads(shaders[0].get_or_init(shader), variant.affine, inked.map(|old| &old.quads[1]))
                },
                |old| old.quads.clone(),
            ),
            blurs: old.map_or_else(|| self.blurs(), |old| old.blurs.clone()),
            #[cfg(feature = "webgl")]
            glow: None,
            #[cfg(not(feature = "webgl"))]
            glow: inked.map_or_else(
                || {
                    let make = |label, shader: &std::cell::OnceCell<_>, source: &str| {
                        let shader = shader.get_or_init(|| module(&self.device, label, source, &variant.ink));
                        glow::pipeline(&self.device, label, shader)
                    };
                    self.compute.then(|| {
                        [
                            make("glow", &shaders[1], glow::SHADER),
                            make("compact glow", &shaders[2], &glow::plain(glow::SHADER)),
                        ]
                    })
                },
                |old| old.glow.clone(),
            ),
            pages: old.map_or_else(|| self.pages(), |old| old.pages.clone()),
            #[cfg(all(target_arch = "wasm32", not(feature = "webgl")))]
            programs: Default::default(),
            variant: variant.clone(),
        }
    }

    /// All of them, without holding up a frame.
    #[cfg(all(target_arch = "wasm32", not(feature = "webgl")))]
    pub async fn compile(&self, palette: &wgpu::Buffer, wanted: &RefCell<Variant>) -> Result<Pipelines, String> {
        let (Some(device), Some(palette)) = (self.device.as_webgpu(), palette.as_webgpu()) else {
            return Err("no WebGPU device".to_owned());
        };
        let mut pipelines: Option<Pipelines> = None;
        loop {
            // The theme can change in the meantime.
            let variant = wanted.borrow().clone();
            if let Some(ready) = pipelines.take_if(|made| made.variant == variant) {
                return Ok(ready);
            }
            let old = pipelines.as_ref();
            let shaders = Shaders::default();
            let make = || self.make(&variant, old, &shaders);
            let previous = old.map(|old| &old.programs);
            let compiled = browser::compile(device, &wasm_bindgen::memory(), palette, previous, &mut || drop(make()));
            let programs = wasm_bindgen_futures::JsFuture::from(compiled)
                .await
                .map_err(|error| crate::dom::get(&error, "message").as_string().unwrap_or_default())?;
            let mut made = None;
            browser::adopt(&programs, &mut || made = Some(make()));
            pipelines = made.map(|made| Pipelines { programs, ..made });
        }
    }

    /// Those for another variant, at once.
    #[cfg(all(target_arch = "wasm32", not(feature = "webgl")))]
    pub fn change(&self, variant: &Variant, old: &Pipelines) -> Pipelines {
        let mut made = None;
        let programs =
            browser::change(&old.programs, &mut || made = Some(self.make(variant, Some(old), &Default::default())));
        Pipelines { programs, ..made.unwrap() }
    }
}
