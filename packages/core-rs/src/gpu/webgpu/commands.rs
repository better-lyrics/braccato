//! One browser call for common playback frames. wgpu exposes the WebGPU
//! device, textures and buffers, but not the pipeline or bind group handles.
//! Create those once from the same shaders and keep their lifetimes with the
//! corresponding wgpu objects.
use super::*;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(raw_module = "../js/commands.js")]
extern "C" {
    #[wasm_bindgen(catch, js_name = textPipelines)]
    fn programs(
        device: &JsValue,
        format: &str,
        text: &str,
        stride: u32,
        memory: &JsValue,
        kind: &str,
    ) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = textBindings)]
    fn text_bindings(program: &JsValue, pages: &JsValue, atlas: &JsValue, buffer: &JsValue)
        -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = submitText)]
    fn submit_text(
        groups: &JsValue,
        texture: &JsValue,
        globals: &JsValue,
        pointer: u32,
        length: u32,
        count: u32,
    ) -> Result<(), JsValue>;
    #[wasm_bindgen(catch, js_name = glowBindings)]
    fn glow_bindings(
        program: &JsValue,
        pages: &JsValue,
        atlas: &JsValue,
        buffer: &JsValue,
        shader: &str,
        size: u32,
    ) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = submitGlow)]
    fn submit_glow(
        groups: &JsValue,
        texture: &JsValue,
        globals: &JsValue,
        pointer: u32,
        length: u32,
        x: u32,
        y: u32,
        depth: u32,
        count: u32,
    ) -> Result<(), JsValue>;
    #[wasm_bindgen(catch, js_name = maskBindings)]
    fn mask_bindings(
        program: &JsValue,
        pages: &JsValue,
        buffer: &JsValue,
        edges: &JsValue,
        atlas: &JsValue,
        scratch: &JsValue,
        viewport: &JsValue,
        empty: &JsValue,
        glyphs: &str,
        blur: &str,
        region: u32,
    ) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = submitMasks)]
    fn submit_masks(
        groups: &JsValue,
        texture: &JsValue,
        globals: &JsValue,
        layer: Option<&JsValue>,
        pointer: u32,
        length: u32,
        edges_ptr: u32,
        edges_length: u32,
        offset: u32,
        ranges: &[u32],
        count: u32,
        sources: u32,
        dirty: u32,
        partial: bool,
    ) -> Result<(), JsValue>;
}

// Auto layouts belong to their pipelines. Keep a target's pipelines and
// bindings together when a panel, coloured glyph or HDR mode comes and goes.
#[derive(Default)]
pub(super) struct Targets<T> {
    // One of each per surface format, SDR then HDR.
    text: [T; 2],
    panels: [T; 2],
    quads: [T; 2],
}

#[derive(Default)]
pub(super) enum Commands {
    #[default]
    New,
    Ready(JsValue),
    Disabled,
}

// Buffers only grow. Pages and atlas replacements reset all three fields.
#[derive(Default)]
pub(super) struct Groups {
    capacity: u64,
    // A cached blur can switch between the compact and regular atlases
    // without replacing either texture.
    text: Option<(bool, JsValue)>,
    glow: Option<JsValue>,
    masks: Option<(u64, JsValue)>,
}

pub(super) struct Draw<'a> {
    pub canvas: &'a [Quad],
    pub upload: &'a [u8],
    pub tiles: Option<(u32, u32)>,
    pub sources: u32,
    /// Number of blur regions to rebuild. Zero draws from resident textures.
    pub dirty: u32,
    pub partial: bool,
}

// Keep the common case on the stack. Larger batches and draws spanning
// several page layers go through the general encoder.
const MAX_LINES: usize = 16;

impl Context {
    pub(super) fn submit_batch(
        &mut self,
        surface: Option<&wgpu::SurfaceTexture>,
        overlay: Option<&wgpu::SurfaceTexture>,
        draw: Draw<'_>,
    ) -> bool {
        let (texture, globals) = match (surface, overlay) {
            (Some(target), None) => (target, &self.canvas_globals),
            (None, Some(target)) => (target, &self.band.as_ref().unwrap().globals),
            // Entering the moving band needs both canvases and two scissored draws.
            _ => return false,
        };
        let Some(pages) = &self.pages else { return false };
        let stream = &self.instances;
        if self.timer.is_some()
            || draw.upload.len() as u64 > stream.capacity
            || pages.mips.iter().any(|line| line.ready < line.wanted)
            || draw.canvas.is_empty()
        {
            return false;
        }
        let commands = &mut self.commands;
        let targets = &mut self.bindings.commands;
        let hdr = self.config.color_space == wgpu::SurfaceColorSpace::ExtendedSrgb;
        let index = usize::from(hdr);
        let mut other = draw.canvas.iter().filter(|q| !q.text_or_blur());
        let (programs_for_target, groups, kind) = match other.next() {
            None => (&mut commands.text[index], &mut targets.text[index], "text"),
            Some(q) if q.wave[2] == Quad::BOX && other.all(|q| q.wave[2] == Quad::BOX) => {
                (&mut commands.panels[index], &mut targets.panels[index], "panels")
            }
            _ => (&mut commands.quads[index], &mut targets.quads[index], "quads"),
        };
        if matches!(programs_for_target, Commands::Disabled) {
            return false;
        }

        let mut ranges = [[0; 2]; MAX_LINES];
        let masks = if draw.dirty == 0 || draw.tiles.is_some() {
            if !self.lines.is_empty() {
                return false;
            }
            None
        } else {
            let (Some((edges, _)), Some(atlas)) = (&self.glyph_data, &self.atlas) else {
                return false;
            };
            let records: &[u8] = as_bytes(&self.geometry.pending);
            if pages.pipelines.format != wgpu::TextureFormat::R8Unorm
                || self.atlas_format != wgpu::TextureFormat::Rgba16Float
                || self.lines.len() > MAX_LINES
                || self.geometry.offset() + records.len() as u64 > edges.size()
            {
                return false;
            }
            let layer = self.lines.first().map(|line| line.layer);
            let ranges = &mut ranges[..self.lines.len()];
            for (item, pair) in self.lines.iter().zip(ranges.iter_mut()) {
                if Some(item.layer) != layer {
                    return false;
                }
                *pair = [item.instances.start, item.instances.end - item.instances.start];
            }
            Some((layer, edges, atlas, records, ranges.as_flattened()))
        };

        let mut encode = || {
            if matches!(programs_for_target, Commands::New) {
                let format = match self.config.format {
                    wgpu::TextureFormat::Rgba16Float => "rgba16float",
                    wgpu::TextureFormat::Rgba8Unorm => "rgba8unorm",
                    wgpu::TextureFormat::Bgra8Unorm => "bgra8unorm",
                    _ => return None,
                };
                *programs_for_target = Commands::Ready(
                    programs(
                        self.device.as_webgpu()?.as_ref(),
                        format,
                        QUAD_SHADER,
                        QUAD_BYTES as u32,
                        &wasm_bindgen::memory(),
                        kind,
                    )
                    .ok()?,
                );
            }
            let Commands::Ready(program) = &*programs_for_target else { return None };
            if groups.capacity != stream.capacity {
                *groups = Groups { capacity: stream.capacity, ..Groups::default() };
            }
            let texture = texture.texture.as_webgpu()?;
            let globals = globals.buffer.as_webgpu()?;
            let count = draw.canvas.len() as u32;
            if let Some((layer, edges, atlas, records, ranges)) = masks {
                if groups.masks.as_ref().is_none_or(|(size, _)| *size != edges.size()) {
                    let group = mask_bindings(
                        program,
                        pages.view.as_webgpu()?.as_ref(),
                        stream.buffer.as_webgpu()?.as_ref(),
                        edges.as_webgpu()?.as_ref(),
                        atlas.views[0].as_webgpu()?.as_ref(),
                        atlas.views[1].as_webgpu()?.as_ref(),
                        self.atlas_globals.buffer.as_webgpu()?.as_ref(),
                        self.empty.as_webgpu()?.as_ref(),
                        GLYPH_SHADER,
                        BLUR_SHADER,
                        REGION_BYTES as u32,
                    )
                    .ok()?;
                    groups.masks = Some((edges.size(), group));
                }
                submit_masks(
                    &groups.masks.as_ref()?.1,
                    texture.as_ref(),
                    globals.as_ref(),
                    match layer {
                        Some(index) => Some(pages.targets[index as usize][0].as_webgpu()?.as_ref()),
                        None => None,
                    },
                    draw.upload.as_ptr() as u32,
                    draw.upload.len() as u32,
                    records.as_ptr() as u32,
                    records.len() as u32,
                    self.geometry.offset() as u32,
                    ranges,
                    count,
                    draw.sources,
                    draw.dirty,
                    draw.partial,
                )
                .ok()
            } else if draw.dirty == 0 {
                if groups.text.as_ref().is_none_or(|(kind, _)| *kind != self.tiled) {
                    let view = if self.tiled {
                        self.glow_view.as_ref()?
                    } else {
                        self.atlas.as_ref().map(|a| &a.views[0]).unwrap_or(&self.empty)
                    };
                    groups.text = Some((
                        self.tiled,
                        text_bindings(
                            program,
                            pages.view.as_webgpu()?.as_ref(),
                            view.as_webgpu()?.as_ref(),
                            stream.buffer.as_webgpu()?.as_ref(),
                        )
                        .ok()?,
                    ));
                }
                submit_text(
                    &groups.text.as_ref()?.1,
                    texture.as_ref(),
                    globals.as_ref(),
                    draw.upload.as_ptr() as u32,
                    draw.upload.len() as u32,
                    count,
                )
                .ok()
            } else {
                let (x, y) = draw.tiles?;
                if groups.glow.is_none() {
                    groups.glow = Some(
                        glow_bindings(
                            program,
                            pages.view.as_webgpu()?.as_ref(),
                            self.glow_view.as_ref()?.as_webgpu()?.as_ref(),
                            stream.buffer.as_webgpu()?.as_ref(),
                            glow::SHADER,
                            glow::MAX_BYTES as u32,
                        )
                        .ok()?,
                    );
                }
                submit_glow(
                    groups.glow.as_ref()?,
                    texture.as_ref(),
                    globals.as_ref(),
                    draw.upload.as_ptr() as u32,
                    draw.upload.len() as u32,
                    x,
                    y,
                    draw.dirty,
                    count,
                )
                .ok()
            }
        };
        if encode().is_none() {
            // No commands were submitted. Retry this frame on the regular
            // encoder and keep using it until a new device is created.
            *programs_for_target = Commands::Disabled;
            *groups = Groups::default();
            return false;
        }
        if !self.lines.is_empty() {
            self.geometry.submitted();
            self.lines.clear();
        }
        true
    }
}
