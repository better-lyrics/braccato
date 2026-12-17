//! One browser call for the common two-pass frame. wgpu exposes the WebGPU
//! device, textures and buffers, but not the pipeline or bind group handles.
//! Create those once from the same shaders and keep their lifetimes with the
//! corresponding wgpu objects.
use super::*;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(raw_module = "../js/commands.js")]
extern "C" {
    #[wasm_bindgen(catch, js_name = glowPipelines)]
    fn pipelines(device: &JsValue, format: &str, text: &str, glow: &str, stride: u32) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = glowBindings)]
    fn bindings(
        pipelines: &JsValue,
        pages: &JsValue,
        atlas: &JsValue,
        buffer: &JsValue,
        size: u32,
    ) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = submitGlow)]
    fn submit(
        groups: &JsValue,
        texture: &JsValue,
        globals: &JsValue,
        data: &[u8],
        x: u32,
        y: u32,
        depth: u32,
        count: u32,
    ) -> Result<(), JsValue>;
}

#[derive(Default)]
pub(super) enum Commands {
    #[default]
    New,
    Ready(JsValue),
    Disabled,
}

impl Context {
    pub(super) fn submit_glow(
        &mut self,
        surface: Option<&wgpu::SurfaceTexture>,
        overlay: Option<&wgpu::SurfaceTexture>,
        grid: [u32; 3],
        canvas: &[Quad],
        upload: &[u8],
    ) -> bool {
        let (texture, globals) = match (surface, overlay) {
            (Some(target), None) => (target, &self.canvas_globals),
            (None, Some(target)) => (target, &self.band.as_ref().unwrap().globals),
            // Entering the moving band needs both canvases and two scissored draws.
            _ => return false,
        };
        let Some(pages) = &self.pages else { return false };
        if matches!(self.commands, Commands::Disabled)
            || self.timer.is_some()
            || self.config.color_space == wgpu::SurfaceColorSpace::ExtendedSrgb
            || !self.lines.is_empty()
            || self.config.format != self.sdr_format
            || upload.len() as u64 > self.instances.capacity
            || pages.mips.iter().any(|line| line.ready < line.wanted)
            || canvas.is_empty()
            || !canvas.iter().all(Quad::text_or_blur)
        {
            return false;
        }
        let [x, y, depth] = grid;
        let mut encode = || {
            if matches!(self.commands, Commands::New) {
                let format = match self.sdr_format {
                    wgpu::TextureFormat::Rgba8Unorm => "rgba8unorm",
                    wgpu::TextureFormat::Bgra8Unorm => "bgra8unorm",
                    _ => return None,
                };
                let device = self.device.as_webgpu()?;
                self.commands = Commands::Ready(
                    pipelines(device.as_ref(), format, QUAD_SHADER, glow::SHADER, QUAD_BYTES as u32).ok()?,
                );
            }
            let Commands::Ready(program) = &self.commands else { return None };
            let stream = &self.instances;
            let groups = &mut self.bindings.commands;
            if groups.as_ref().is_none_or(|(capacity, _)| *capacity != stream.capacity) {
                let atlas = self.glow_view.as_ref()?.as_webgpu()?;
                let group = bindings(
                    program,
                    pages.view.as_webgpu()?.as_ref(),
                    atlas.as_ref(),
                    stream.buffer.as_webgpu()?.as_ref(),
                    glow::MAX_BYTES as u32,
                )
                .ok()?;
                *groups = Some((stream.capacity, group));
            }
            submit(
                &groups.as_ref()?.1,
                texture.texture.as_webgpu()?.as_ref(),
                globals.buffer.as_webgpu()?.as_ref(),
                upload,
                x,
                y,
                depth,
                canvas.len() as u32,
            )
            .ok()
        };
        if encode().is_none() {
            // No commands were submitted. Retry this frame on the regular
            // encoder and keep using it until a new device is created.
            self.commands = Commands::Disabled;
            self.bindings.commands = None;
            return false;
        }
        true
    }
}
