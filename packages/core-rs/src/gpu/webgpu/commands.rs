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
        palette: &JsValue,
        affine: bool,
    ) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = textBindings)]
    fn text_bindings(program: &JsValue, pages: &JsValue, atlas: &JsValue, buffer: &JsValue)
        -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = glowBindings)]
    fn glow_bindings(
        program: &JsValue,
        pages: &JsValue,
        atlas: &JsValue,
        buffer: &JsValue,
        shader: &str,
        size: u32,
        result: &JsValue,
        from: &JsValue,
        to: Option<&JsValue>,
    ) -> Result<JsValue, JsValue>;
    // The lists are copies: recording a background first can grow the Wasm memory, which ends views of it.
    #[wasm_bindgen(catch, js_name = submitBatch)]
    fn submit_frame(
        groups: &JsValue,
        texture: &JsValue,
        globals: &JsValue,
        rest: Option<&js_sys::Array>,
        pointer: u32,
        length: u32,
        tiles: u32,
        copies: Option<Vec<u32>>,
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
        layers: &js_sys::Array,
        texture: &JsValue,
        pages_code: &str,
        glyphs: &str,
        blur: &str,
        region: u32,
    ) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = submitMasks)]
    fn submit_masks(
        groups: &JsValue,
        texture: &JsValue,
        globals: &JsValue,
        rest: Option<&js_sys::Array>,
        pointer: u32,
        length: u32,
        edges_ptr: u32,
        edges_length: u32,
        offset: u32,
        ranges: Vec<u32>,
        line_count: u32,
        glow: Option<&JsValue>,
        tiles: u32,
        copies: Option<Vec<u32>>,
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
    trails: [T; 2],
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
    // The canvas reads the blur atlas or, second, the glows' own texture. It
    // can switch between them without replacing either.
    text: [Option<JsValue>; 2],
    // To copy, to show, and to show with the plain shader.
    glow: [Option<JsValue>; 3],
    masks: Option<(u64, JsValue)>,
}

pub(super) struct Draw<'a> {
    pub canvas: &'a [Quad],
    pub upload: &'a [u8],
    pub tiles: Option<u32>,
    /// Whether `glow::plain` can draw them.
    pub plain: bool,
    /// From `glow::copies`, if the canvas reads the glows from the blur atlas.
    pub copies: Option<&'a [[u32; 6]]>,
    pub sources: u32,
    /// Number of blur regions to rebuild. Zero draws from resident textures.
    pub dirty: u32,
    pub partial: bool,
}

// A mask update uses one triple and a mip rectangle uses two. Bound
// the stack scratch space and leave larger batches to the wgpu encoder.
const MAX_LINES: usize = 16;
type Ranges = [[u32; 3]; 3 * MAX_LINES];

fn pack_ranges<'a>(ranges: &'a mut Ranges, lines: &[MaskLine], mips: &[LineMips]) -> Option<&'a [u32]> {
    if lines.len() > MAX_LINES {
        return None;
    }
    let mut used = lines.len();
    for (item, range) in lines.iter().zip(ranges.iter_mut()) {
        *range = [item.layer, item.instances.start, item.instances.end - item.instances.start];
    }
    // Layers are independent. Preserve the order of edits within a layer
    // while keeping interleaved updates to it in a single render pass.
    if used > 2 {
        ranges[..used].sort_by_key(|range| range[0]);
    }
    if !mips.is_empty() {
        // All finer levels must be written before their descendants sample
        // them. Don't advance ready until the entire submission succeeds.
        for level in 1..PAGE_LEVELS {
            for line in mips.iter().filter(|line| line.ready < level && level <= line.wanted) {
                let [x, y, width, height] = line.scissor(level);
                *ranges.get_mut(used)? = [level, line.layer, x];
                *ranges.get_mut(used + 1)? = [y, width, height];
                used += 2;
            }
        }
    }
    Some(ranges[..used].as_flattened())
}

impl Context {
    pub(super) fn submit_batch(&mut self, frame: &presentation::Surfaces, draw: Draw<'_>) -> bool {
        let (texture, globals) = match (&frame.strips[0], &frame.base) {
            (Some(texture), _) => (texture, &self.strips[0].globals),
            (None, Some(texture)) => (texture, &self.canvas_globals),
            _ => return false,
        };
        let Some(pages) = &self.pages else { return false };
        let stream = &self.instances;
        if self.timer.is_some() || draw.upload.len() as u64 > stream.capacity || draw.canvas.is_empty() {
            return false;
        }
        let [atlas, scratch] = Self::atlas_views(&self.atlas, &self.empty);
        let commands = &mut self.commands;
        let targets = &mut self.bindings.commands;
        let hdr = self.config.color_space == wgpu::SurfaceColorSpace::ExtendedSrgb;
        let index = usize::from(hdr);
        // The most complex quad picks the shader for the whole pass.
        let mut other = draw.canvas.iter().filter(|q| !q.text_or_blur());
        let (programs_for_target, groups, kind) = match other.next() {
            None if !hdr && draw.canvas.iter().any(|q| q.wave[1] != 0.) => {
                (&mut commands.trails[index], &mut targets.trails[index], "trails")
            }
            None => (&mut commands.text[index], &mut targets.text[index], "text"),
            Some(q) if q.wave[2] == Quad::BOX && other.all(|q| q.wave[2] == Quad::BOX) => {
                (&mut commands.panels[index], &mut targets.panels[index], "panels")
            }
            _ => (&mut commands.quads[index], &mut targets.quads[index], "quads"),
        };
        if matches!(programs_for_target, Commands::Disabled) {
            return false;
        }

        let need_mips = pages.mips.iter().any(|line| line.ready < line.wanted);
        let mut ranges = [[0; 3]; 3 * MAX_LINES];
        let masks = if self.lines.is_empty() && !need_mips && (draw.dirty == 0 || draw.tiles.is_some()) {
            None
        } else {
            let Some((edges, _)) = &self.glyph_data else {
                return false;
            };
            let records: &[u8] = as_bytes(&self.geometry.pending);
            if pages.pipelines.format != wgpu::TextureFormat::R8Unorm
                || self.atlas_format != wgpu::TextureFormat::Rgba16Float
                || records.len() as u64 > edges.size()
            {
                return false;
            }
            let mips = if need_mips { &pages.mips[..] } else { &[] };
            let Some(work) = pack_ranges(&mut ranges, &self.lines, mips) else { return false };
            Some((edges, records, work))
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
                        self.ink.quad(),
                        QUAD_BYTES as u32,
                        &wasm_bindgen::memory(),
                        kind,
                        self.palette.as_webgpu()?.as_ref(),
                        self.affine,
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
            // Keep the common single-target call allocation-free. Where the strip moves,
            // the rows above and below it use the same upload and command encoder.
            let mut rest = None;
            for (texture, strip) in frame.strips.iter().zip(&self.strips).skip(1) {
                if let Some(texture) = texture {
                    let targets = rest.get_or_insert_with(js_sys::Array::new);
                    targets.push(texture.texture.as_webgpu()?.as_ref());
                    targets.push(strip.globals.buffer.as_webgpu()?.as_ref());
                }
            }
            let count = draw.canvas.len() as u32;
            let shown = usize::from(self.tiled);
            let atlas_view = if self.tiled { &self.glow_target.as_ref()?.view } else { atlas };
            // With new masks, a frame reads the glows from here even if none changed.
            let glowing = draw.tiles.is_some() || (self.tiled && masks.is_some());
            let glow = &mut groups.glow[shown + usize::from(draw.plain)];
            if glowing && glow.is_none() {
                let target = self.glow_target.as_ref()?;
                let copied = if self.tiled { None } else { Some(self.atlas.as_ref()?.textures[0].as_webgpu()?) };
                let shader = self.ink.glow();
                let plain = draw.plain.then(|| glow::plain(shader));
                *glow = Some(
                    glow_bindings(
                        program,
                        pages.view.as_webgpu()?.as_ref(),
                        atlas_view.as_webgpu()?.as_ref(),
                        stream.buffer.as_webgpu()?.as_ref(),
                        plain.as_deref().unwrap_or(shader),
                        glow::MAX_BYTES as u32,
                        target.view.as_webgpu()?.as_ref(),
                        target.texture.as_webgpu()?.as_ref(),
                        copied.map(|texture| texture.as_ref()),
                    )
                    .ok()?,
                );
            }
            if let Some((edges, records, ranges)) = masks {
                if groups.masks.as_ref().is_none_or(|(size, _)| *size != edges.size()) {
                    // Growing the line pages invalidates these views and their bind groups together.
                    let layers = js_sys::Array::new();
                    for targets in &pages.targets {
                        let levels = js_sys::Array::new();
                        for target in targets {
                            levels.push(target.as_webgpu()?.as_ref());
                        }
                        layers.push(&levels);
                    }
                    let group = mask_bindings(
                        program,
                        pages.view.as_webgpu()?.as_ref(),
                        stream.buffer.as_webgpu()?.as_ref(),
                        edges.as_webgpu()?.as_ref(),
                        atlas.as_webgpu()?.as_ref(),
                        scratch.as_webgpu()?.as_ref(),
                        self.atlas_globals.buffer.as_webgpu()?.as_ref(),
                        self.empty.as_webgpu()?.as_ref(),
                        &layers,
                        pages.texture.as_webgpu()?.as_ref(),
                        PAGES_SHADER,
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
                    rest.as_ref(),
                    draw.upload.as_ptr() as u32,
                    draw.upload.len() as u32,
                    records.as_ptr() as u32,
                    records.len() as u32,
                    0,
                    ranges.to_vec(),
                    self.lines.len() as u32,
                    if glowing { glow.as_ref() } else { None },
                    draw.tiles.unwrap_or(0),
                    draw.copies.map(|c| c.as_flattened().to_vec()),
                    count,
                    draw.sources,
                    draw.dirty,
                    draw.partial,
                )
                .ok()
            } else {
                let (bindings, tiles) = if draw.dirty == 0 {
                    if groups.text[shown].is_none() {
                        groups.text[shown] = Some(
                            text_bindings(
                                program,
                                pages.view.as_webgpu()?.as_ref(),
                                atlas_view.as_webgpu()?.as_ref(),
                                stream.buffer.as_webgpu()?.as_ref(),
                            )
                            .ok()?,
                        );
                    }
                    (groups.text[shown].as_ref()?, 0)
                } else {
                    (glow.as_ref()?, draw.tiles?)
                };
                submit_frame(
                    bindings,
                    texture.as_ref(),
                    globals.as_ref(),
                    rest.as_ref(),
                    draw.upload.as_ptr() as u32,
                    draw.upload.len() as u32,
                    tiles,
                    draw.copies.map(|c| c.as_flattened().to_vec()),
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
        if need_mips {
            for line in &mut self.pages.as_mut().unwrap().mips {
                line.ready = line.ready.max(line.wanted);
            }
        }
        if !self.lines.is_empty() {
            self.geometry.clear();
            self.lines.clear();
        }
        true
    }
}
