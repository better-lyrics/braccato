//! WebGPU rendering through wgpu. Line pages hold rasterized lines and
//! an atlas holds the most recent blur results.
//!
//! After updating the line pages a frame may draw blur jobs into the
//! atlas, run the two blur passes and draw the changed canvas regions. Each instance is an axis-aligned quad cut out of a
//! texture: a line in the line pages, whose red channel holds the text's coverage, or a region of
//! the blur atlas. What a quad shows is decided per fragment from four numbers: the colour where it
//! is unlit, the colour where it is lit, a linear ramp across the texture that says how lit each
//! column is, and which kind of texel it reads.
//!
//! The line pages are one array texture. Each line is packed onto a shelf of a layer, with a margin
//! around it so that the mip levels the blur jobs read do not bleed in from its neighbours. Quads are
//! painted in the line's own texel coordinates and moved onto its place by `LineTexture::place`.
//! A draw only builds mip levels requested by blur jobs, using `src/shaders/pages.wgsl`.
//!
//! Glows, the instrumental note's glow and blurred lines are Gaussian blurs. For changed regions:
//!
//! 1. What is to be blurred (a glowing word's lit letters in the glow colour, the note's filled part,
//!    a whole line) is drawn with the ordinary quads into a region of the atlas, scaled down so its
//!    standard deviation spans 1.5 to 3 texels. The quads read the line pages' mip level for that
//!    scale, so the shrinking averages properly.
//! 2. Every region is blurred across, then down, by the blur pipeline (`src/shaders/blur.wgsl`), one
//!    instanced draw per direction for all of them.
//! 3. Each region is drawn onto the canvas as one quad, scaled back up with bilinear filtering.
//!
//! Small single-colour text glows combine steps 1 and 2 in a single compute pass.
//! They composite and blur scalar coverage in workgroup memory at one to three texels per sigma.
//! Beside a cached blur of whole lines, their result is copied into the atlas.
//!
//! Coordinates follow WebGPU everywhere: row 0 of a texture, drawn into or read, is its top row.
//!
//! The device arrives asynchronously, a few frames after the view is made. Until then, and while a
//! lost device is replaced, nothing is drawn and no line is placed; `is_ready` says which. Once it
//! arrives the view is woken to draw.

use super::*;
#[cfg(all(target_arch = "wasm32", not(feature = "webgl")))]
mod commands;
mod glow;
#[cfg(target_arch = "wasm32")]
mod presentation;
#[cfg(any(target_arch = "wasm32", test))]
mod rows;
use crate::raster::Pixels;
#[cfg(target_arch = "wasm32")]
use presentation::Strip;
#[cfg(target_arch = "wasm32")]
use rows::{Patch, Rows, Split};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
#[cfg(target_arch = "wasm32")]
use std::sync::Arc;

#[cfg(target_arch = "wasm32")]
use web_sys::HtmlCanvasElement;

const QUAD_BYTES: u64 = std::mem::size_of::<Quad>() as u64;
const REGION_BYTES: u64 = std::mem::size_of::<BlurRegion>() as u64;

#[cfg(not(feature = "webgl"))]
const QUAD_SHADER: &str = include_str!(concat!(env!("OUT_DIR"), "/quad.wgsl"));
#[cfg(not(feature = "webgl"))]
const GLYPH_SHADER: &str = include_str!(concat!(env!("OUT_DIR"), "/glyphs.wgsl"));
#[cfg(not(feature = "webgl"))]
const BLUR_SHADER: &str = include_str!("../shaders/blur.wgsl");
#[cfg(not(feature = "webgl"))]
const PAGES_SHADER: &str = include_str!("../shaders/pages.wgsl");

#[cfg(feature = "webgl")]
const QUAD_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/quad.ir"));
#[cfg(feature = "webgl")]
const GLYPH_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/glyphs_texture.ir"));
#[cfg(feature = "webgl")]
const BLUR_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/blur.ir"));
#[cfg(feature = "webgl")]
const PAGES_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/pages.ir"));

/// `Globals` in the shaders: viewport, fades, visible rows, HDR flag, five mask vectors and the edge color.
const GLOBALS_BYTES: u64 = 128;

/// Exact and static weights need only the red channel. Interpolated
/// weights pack their three samples into the same texel.
#[derive(Clone)]
struct PagePipelines {
    format: wgpu::TextureFormat,
    glyphs: wgpu::RenderPipeline,
    downsample: wgpu::RenderPipeline,
}

impl PagePipelines {
    fn stride(&self) -> u32 {
        if self.format == wgpu::TextureFormat::R8Unorm {
            1
        } else {
            4
        }
    }
}

/// Levels of a resident line built so far and requested by blur jobs.
struct LineMips {
    upload: u64,
    layer: u32,
    at: (u32, u32),
    held: (u32, u32),
    ready: u32,
    wanted: u32,
    /// On levels already built for the last upload, only the changed
    /// rectangle needs to be averaged again.
    patch_through: u32,
    patch: [u32; 4],
}

impl LineMips {
    fn update(&mut self, upload: u64, at: (u32, u32), size: (u32, u32)) {
        self.upload = upload;
        if self.ready == 0 && self.patch_through != 0 {
            // Multiple dirty shelves can be updated before any mip is read.
            let [x, y, w, h] = self.patch;
            let (left, top) = (x.min(at.0), y.min(at.1));
            self.patch = [left, top, (x + w).max(at.0 + size.0) - left, (y + h).max(at.1 + size.1) - top];
        } else {
            self.patch = [at.0, at.1, size.0, size.1];
            // Rebuild levels skipped since an intervening downsample in full.
            self.patch_through = self.ready;
        }
        self.ready = 0;
        self.wanted = 0;
    }

    fn scissor(&self, level: u32) -> [u32; 4] {
        let [x, y, w, h] = if level <= self.patch_through { self.patch } else { [0, 0, self.held.0, self.held.1] };
        let step = 1 << level;
        [
            (self.at.0 + x) / step,
            (self.at.1 + y) / step,
            (x + w).div_ceil(step) - x / step,
            (y + h).div_ceil(step) - y / step,
        ]
    }
}

/// The line pages: one array texture, and where the lines are in it.
struct Pages {
    pipelines: PagePipelines,
    mips: Vec<LineMips>,
    texture: wgpu::Texture,
    /// Every layer and level, as the quads read them.
    view: wgpu::TextureView,
    /// Each layer's levels as render targets, `[layer][level]`: to clear a line's space and make its
    /// mip levels.
    targets: Vec<Vec<wgpu::TextureView>>,
    /// Each level but the coarsest, every layer, as what the next level is made from.
    finer: Vec<wgpu::BindGroup>,
    shelves: Shelves,
    generation: u32,
}

/// Two textures the size of the atlas, blurred from one into the other and back.
struct Atlas {
    // Held so the views stay valid: dropping a texture destroys it.
    textures: [wgpu::Texture; 2],
    views: [wgpu::TextureView; 2],
    width: u32,
    height: u32,
}

#[derive(Default)]
struct Fade {
    edge_color: [f32; 4],
    hdr: bool,
    edges: [(f32, f32); 2],
    mask: Option<[f32; 20]>,
}

impl Fade {
    fn for_atlas(&self) -> Self {
        Self { edge_color: self.edge_color, hdr: self.hdr, ..Self::default() }
    }
}

/// One target's viewport and fade uniforms.
struct Globals {
    buffer: wgpu::Buffer,
}

impl Globals {
    fn new(device: &wgpu::Device, label: &'static str) -> Globals {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: GLOBALS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Globals { buffer }
    }

    /// Writes the target size and edge fade.
    fn write(&self, queue: &wgpu::Queue, size: (f32, f32), fade: &Fade, top_skip: f32, height: f32) {
        self.write_inset(queue, size, fade, top_skip, height, 0.);
    }

    fn write_inset(&self, queue: &wgpu::Queue, size: (f32, f32), fade: &Fade, top_skip: f32, height: f32, left: f32) {
        let [top, bottom] = fade.edges.map(|(px, fraction)| (px + fraction * size.1).max(0.));
        let mut data = [0.; 32];
        data[..8].copy_from_slice(&[size.0, size.1, top, bottom, top_skip, height, left, u8::from(fade.hdr) as f32]);
        if let Some(stops) = &fade.mask {
            data[2] = -1.;
            data[8..28].copy_from_slice(stops);
        }
        data[28..].copy_from_slice(&fade.edge_color);
        queue.write_buffer(&self.buffer, 0, as_bytes(&data));
    }
}

/// A vertex buffer of instances, grown when a frame brings more than it holds.
struct Stream {
    buffer: wgpu::Buffer,
    capacity: u64,
    label: &'static str,
}

impl Stream {
    fn new(device: &wgpu::Device, label: &'static str, capacity: u64) -> Stream {
        Stream { buffer: Stream::buffer(device, label, capacity), capacity, label }
    }

    fn buffer(device: &wgpu::Device, label: &'static str, size: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// Writes `data` to the start of the buffer, straight out of wasm memory.
    fn write(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &[u8]) {
        let size = data.len() as u64;
        if size > self.capacity {
            self.capacity = size.next_power_of_two();
            self.buffer = Stream::buffer(device, self.label, self.capacity);
        }
        queue.write_buffer(&self.buffer, 0, data);
    }
}

/// The bind groups the frame's draws use, made again when the pages or the atlas they name change.
#[derive(Default)]
struct Bindings {
    #[cfg(all(target_arch = "wasm32", not(feature = "webgl")))]
    commands: commands::Targets<commands::Groups>,
    canvas: Option<wgpu::BindGroup>,
    #[cfg(target_arch = "wasm32")]
    strips: Vec<wgpu::BindGroup>,
    jobs: Option<wgpu::BindGroup>,
    /// Reading the atlas's first texture, and its second.
    blur: Option<[wgpu::BindGroup; 2]>,
    glow: Option<(u64, wgpu::BindGroup)>,
}

use bytemuck::cast_slice as as_bytes;
use send_wrapper::SendWrapper;

/// Where the device the view is waiting for lands, once it has been made or has failed to be.
#[cfg(target_arch = "wasm32")]
type Connection = Rc<RefCell<Option<Result<Context, String>>>>;

pub struct Gpu {
    pub drawn: u64,
    pub(crate) uploads: u64,
    pub glyph_instances: u64,
    fade: Fade,
    #[cfg(target_arch = "wasm32")]
    canvas: HtmlCanvasElement,
    context: Option<Context>,
    #[cfg(target_arch = "wasm32")]
    connecting: Option<Connection>,
    #[cfg(target_arch = "wasm32")]
    preference: wgpu::PowerPreference,
    /// Asks the view for a frame: when a device arrives or is lost.
    #[cfg(target_arch = "wasm32")]
    wake: Option<Rc<dyn Fn()>>,
    /// The canvas's size in device pixels, and in CSS pixels, which quads are given in.
    canvas_px: (u32, u32),
    canvas_css: (f32, f32),
    skip: u32,
    #[cfg(target_arch = "wasm32")]
    column_step: u32,
    #[cfg(target_arch = "wasm32")]
    stage: bool,
    #[cfg(target_arch = "wasm32")]
    single_canvas: bool,
    /// The size a line needed that the pages could not hold: the renderer resets them before the
    /// next frame, at least this large.
    pages_wanted: Option<(u32, u32)>,
    sampled_masks: bool,
    affine: bool,
    pages_generation: u32,
    /// The lines' places are gone with a lost device's pages: the renderer releases every line.
    reset_wanted: bool,
    /// Whether GPU timing was asked for, kept for a device that is still to come.
    profiling: bool,
    /// Whether what the textures hold has changed since the last frame drawn: a frame with the same
    /// instances then still draws.
    changed: bool,
}

/// GPU time per frame, from timestamp queries, when profiling is on and the browser allows them.
/// Time the main submission from its first mask, mip or composite pass through the canvas.
/// Earlier uploads and exceptional mid-frame flushes are outside this span.
struct Timer {
    queries: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readback: Vec<wgpu::Buffer>,
    /// The slots not waiting on a readback.
    free: Rc<RefCell<Vec<usize>>>,
    timings: Rc<RefCell<Timings>>,
    /// The slot this frame writes into, if one was free.
    active: Option<usize>,
    started: Cell<bool>,
}

#[derive(Default)]
struct Timings {
    /// Exponential average of GPU milliseconds per frame.
    average_ms: f64,
    /// Each frame's GPU milliseconds, until taken.
    samples: Vec<f32>,
}

/// Frames timed at once: past that, a frame goes untimed until a readback lands.
const TIMER_SLOTS: usize = 8;
const SLOT_QUERIES: u32 = 2;
const SLOT_BYTES: u64 = SLOT_QUERIES as u64 * 8;
/// Where each slot's resolved timestamps go in the resolve buffer: WebGPU wants 256-byte steps.
const RESOLVE_STRIDE: u64 = 256;

impl Timer {
    fn new(device: &wgpu::Device) -> Timer {
        let queries = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: None,
            ty: wgpu::QueryType::Timestamp,
            count: TIMER_SLOTS as u32 * SLOT_QUERIES,
        });
        let resolve = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: RESOLVE_STRIDE * TIMER_SLOTS as u64,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = (0..TIMER_SLOTS)
            .map(|_| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: None,
                    size: SLOT_BYTES,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })
            .collect();
        Timer {
            queries,
            resolve,
            readback,
            free: Rc::new(RefCell::new((0..TIMER_SLOTS).rev().collect())),
            timings: Rc::default(),
            active: None,
            started: Cell::new(false),
        }
    }

    fn begin(&mut self) {
        self.active = self.free.borrow_mut().pop();
        self.started.set(false);
    }

    fn writes(&self, canvas: bool) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        let first = self.active? as u32 * SLOT_QUERIES;
        let start = !self.started.replace(true);
        if !start && !canvas {
            return None;
        }
        Some(wgpu::RenderPassTimestampWrites {
            query_set: &self.queries,
            beginning_of_pass_write_index: start.then_some(first),
            end_of_pass_write_index: canvas.then_some(first + 1),
        })
    }

    fn end(&mut self, encoder: &mut wgpu::CommandEncoder) -> Option<usize> {
        let slot = self.active.take()?;
        let first = slot as u32 * SLOT_QUERIES;
        let offset = RESOLVE_STRIDE * slot as u64;
        encoder.resolve_query_set(&self.queries, first..first + SLOT_QUERIES, &self.resolve, offset);
        encoder.copy_buffer_to_buffer(&self.resolve, offset, &self.readback[slot], 0, SLOT_BYTES);
        Some(slot)
    }

    fn read(&self, slot: usize) {
        let state = SendWrapper::new((self.readback[slot].clone(), self.free.clone(), self.timings.clone()));
        self.readback[slot].slice(..).map_async(wgpu::MapMode::Read, move |result| {
            let (buffer, free, timings) = &*state;
            if result.is_ok() {
                // A pass the browser could not time reads as zeros.
                let span = buffer.slice(..).get_mapped_range().ok().and_then(|data| {
                    let start = u64::from_le_bytes(data[..8].try_into().unwrap());
                    let end = u64::from_le_bytes(data[8..].try_into().unwrap());
                    (start > 0 && end > start).then(|| end - start)
                });
                buffer.unmap();
                if let Some(ns) = span {
                    let ms = ns as f64 / 1e6;
                    let mut timings = timings.borrow_mut();
                    timings.average_ms = timings.average_ms * 0.9 + ms * 0.1;
                    if timings.samples.len() < 1 << 16 {
                        timings.samples.push(ms as f32);
                    }
                }
            }
            free.borrow_mut().push(slot);
        });
    }
}

/// Instances include the clearing rectangles, before the glyphs they clear for.
struct MaskLine {
    layer: u32,
    instances: std::ops::Range<u32>,
}

/// Regions never overlap, so each cached rectangle tracks its own last
/// draw. Reusing one for a subpixel change must not move its reference
/// point when another region is redrawn.
#[derive(Default)]
struct BlurCache {
    entries: Vec<BlurEntry>,
    dirty: Vec<usize>,
}

#[derive(Default)]
struct BlurEntry {
    upload: u64,
    region: BlurRegion,
    quads: Vec<Quad>,
}

impl BlurCache {
    fn compare(&mut self, inputs: &[BlurInput], quads: &[Quad], resized: bool) {
        self.dirty.clear();
        for (i, input) in inputs.iter().enumerate() {
            if !resized
                && self.entries.get(i).is_some_and(|old| {
                    old.upload == input.upload
                        && old.region == input.region
                        && as_bytes::<_, u8>(&old.quads) == as_bytes::<_, u8>(&quads[input.quads.clone()])
                })
            {
                continue;
            }
            if resized || !self.near(i, input, quads) {
                self.dirty.push(i);
            }
        }
    }

    fn near(&self, i: usize, input: &BlurInput, quads: &[Quad]) -> bool {
        let Some(old) = self.entries.get(i) else { return false };
        if old.upload != input.upload
            || old.region.rect != input.region.rect
            || old.quads.len() != input.quads.len()
            || (old.region.params[0] - input.region.params[0]).abs() > 1. / 128.
            // The number of taps is discrete even when sigma changes smoothly.
            || (3. * old.region.params[0]).ceil() != (3. * input.region.params[0]).ceil()
        {
            return false;
        }
        let prior = &old.quads;
        let current = &quads[input.quads.clone()];
        prior.iter().zip(current).all(|(a, b)| {
            // Allow only flat, tinted glyph masks. A shape, emoji,
            // highlight sweep or extended colour keeps exact matching.
            // Brighter edges get a proportionally smaller movement budget.
            let shift = (a.rect[0] - b.rect[0]).abs().max((a.rect[1] - b.rect[1]).abs());
            (a.wave[2] as u32) % 4 == 1
                && a.ramp[3] == 0.
                && a.wave[1] == 0.
                && a.unlit == a.lit
                && b.unlit == b.lit
                && a.uv == b.uv
                && a.wave == b.wave
                && a.ramp == b.ramp
                && a.rect[2..] == b.rect[2..]
                && shift * a.lit[3].max(b.lit[3]).max(0.25) <= 1. / 128.
                && a.lit.iter().zip(b.lit).all(|(&x, y)| x <= a.lit[3] && y <= b.lit[3] && (x - y).abs() <= 1. / 2048.)
        })
    }

    fn remember(&mut self, inputs: &[BlurInput], quads: &[Quad]) {
        // Keep each comparison anchored to the last pixels actually
        // rendered in that rectangle, even when its neighbours change.
        self.entries.resize_with(inputs.len(), BlurEntry::default);
        for &i in &self.dirty {
            let input = &inputs[i];
            let entry = &mut self.entries[i];
            entry.upload = input.upload;
            entry.region = input.region;
            entry.quads.clear();
            entry.quads.extend_from_slice(&quads[input.quads.clone()]);
        }
    }
}

fn palette_buffer(device: &wgpu::Device) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Video palette"),
        size: 48,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Everything made from the device: what a frame draws with, and what it draws from.
struct Context {
    // Held for the surface's sake.
    _instance: wgpu::Instance,
    device: wgpu::Device,
    queue: wgpu::Queue,
    #[cfg(target_arch = "wasm32")]
    surface: wgpu::Surface<'static>,
    #[cfg(not(target_arch = "wasm32"))]
    output: Option<wgpu::Texture>,
    #[cfg(target_arch = "wasm32")]
    config: wgpu::SurfaceConfiguration,
    #[cfg(not(target_arch = "wasm32"))]
    config: OutputSize,
    affine: bool,
    sdr_format: wgpu::TextureFormat,
    #[cfg(target_arch = "wasm32")]
    can_hdr: bool,
    /// Whether the surface holds `config`.
    configured: bool,
    #[cfg(target_arch = "wasm32")]
    owner: Rc<shared::Owner>,

    quad_layout: wgpu::BindGroupLayout,
    blur_layout: wgpu::BindGroupLayout,
    quad_to_canvas: wgpu::RenderPipeline,
    text_to_canvas: wgpu::RenderPipeline,
    quad_to_atlas: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    clear_blur: wgpu::RenderPipeline,
    glow: Option<wgpu::ComputePipeline>,
    glow_target: Option<glow::Target>,
    tiled: bool,
    blur_cache: BlurCache,
    page_pipelines: [PagePipelines; 2],
    glyph_data: Option<(wgpu::Buffer, wgpu::BindGroup)>,
    geometry: crate::raster::Geometry,
    lines: Vec<MaskLine>,

    /// A frame's instances: see `Gpu::draw`.
    instances: Stream,
    /// The instances being gathered for this frame, and those of the frame the canvas shows, with
    /// the atlas size it was drawn with.
    upload: Vec<u8>,
    #[cfg(target_arch = "wasm32")]
    kept: rows::Ends,
    shown: Vec<Quad>,
    #[cfg(target_arch = "wasm32")]
    patches: Vec<Patch>,
    #[cfg(target_arch = "wasm32")]
    split: Split,
    #[cfg(target_arch = "wasm32")]
    strips: Vec<Strip>,
    /// The changing strip's rows, and the ends of the scene that do not reach them.
    #[cfg(target_arch = "wasm32")]
    window: Option<(Rows, rows::Ends)>,
    #[cfg(all(target_arch = "wasm32", not(feature = "webgl")))]
    commands: commands::Targets<commands::Commands>,
    shown_atlas: Option<(u32, u32)>,
    ink: Ink,
    palette: wgpu::Buffer,
    #[cfg(target_arch = "wasm32")]
    palette_generation: u64,
    palette_dirty: bool,
    canvas_globals: Globals,
    atlas_globals: Globals,
    line_sampler: wgpu::Sampler,
    blur_sampler: wgpu::Sampler,
    /// Bound in the atlas's place while there is no atlas or while the atlas is drawn into.
    empty: wgpu::TextureView,
    _empty_texture: wgpu::Texture,
    /// Half floats where they can be drawn into, blended and filtered, so faint glows do not band.
    atlas_format: wgpu::TextureFormat,
    max_texture_size: u32,
    timestamps: bool,

    pages: Option<Pages>,
    atlas: Option<Atlas>,
    bindings: Bindings,
    timer: Option<Timer>,
}

/// The adapter and device one backend gave, with the canvas's surface.
struct Connected {
    #[cfg(target_arch = "wasm32")]
    owner: Rc<shared::Owner>,
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    #[cfg(target_arch = "wasm32")]
    surface: wgpu::Surface<'static>,
}

#[cfg(target_arch = "wasm32")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum DeviceFault {
    Lost,
    CanvasImport,
}

// On hybrid systems Dawn can fail to import the browser compositor's image.
// Depending on the two Vulkan drivers, this can be a validation error on a
// live device or a device loss. Some versions only print the Vulkan result.
#[cfg(any(target_arch = "wasm32", test))]
fn canvas_import_failed(message: &str) -> bool {
    (message.contains("Requested allocation size") && message.contains("smaller than the image requires"))
        || message.contains("VK_ERROR_INVALID_EXTERNAL_HANDLE")
        || message.contains("Unknown VkResult: -1000072003")
}

#[cfg(target_arch = "wasm32")]
fn watch_device(device: &wgpu::Device, wake: Rc<dyn Fn()>) -> Rc<Cell<Option<DeviceFault>>> {
    let fault = Rc::new(Cell::new(None));
    let flag = fault.clone();
    let report = Arc::new(SendWrapper::new(move |why| {
        let first = flag.get().is_none();
        // One bad canvas can trigger both callbacks. Preserve the cause
        // regardless of their order, and request only one recovery frame.
        if first || why == DeviceFault::CanvasImport {
            flag.set(Some(why));
        }
        if first {
            wake();
        }
    }));
    let on_error = report.clone();
    device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
        let message = error.to_string();
        if canvas_import_failed(&message) {
            on_error(DeviceFault::CanvasImport);
        }
        web_sys::console::error_1(&format!("[braccato] GPU error: {message}").into());
    }));
    device.set_device_lost_callback(move |reason, message| {
        if reason == wgpu::DeviceLostReason::Destroyed {
            report(DeviceFault::Lost);
            return;
        }
        web_sys::console::warn_1(&format!("[braccato] GPU device lost: {message}").into());
        report(if canvas_import_failed(&message) { DeviceFault::CanvasImport } else { DeviceFault::Lost });
    });
    fault
}

#[cfg(target_arch = "wasm32")]
async fn connect(
    canvas: HtmlCanvasElement,
    wake: Rc<dyn Fn()>,
    preference: wgpu::PowerPreference,
) -> Result<Context, String> {
    if cfg!(feature = "webgl") {
        let connected = request_device(&canvas, preference, wgpu::Backends::GL).await?;
        return Context::new(connected, wake);
    }
    // An adapter can expire before its device is made, as Chrome's does when it starts its GPU
    // client over; the answer to a failed request is a fresh adapter, so there is a second try.
    let mut webgpu = String::new();
    for _ in 0..2 {
        match request_device(&canvas, preference, wgpu::Backends::BROWSER_WEBGPU).await {
            Ok(connected) => return Context::new(connected, wake),
            Err(error) => webgpu = error,
        }
    }
    Err(webgpu)
}

#[cfg(target_arch = "wasm32")]
mod shared;
#[cfg(target_arch = "wasm32")]
use shared::request_device;

struct Spec<'a> {
    label: &'static str,
    layout: Option<&'a wgpu::PipelineLayout>,
    module: &'a wgpu::ShaderModule,
    vertex: &'static str,
    fragment: &'static str,
    buffers: &'a [Option<wgpu::VertexBufferLayout<'a>>],
    strip: bool,
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
}
fn render_pipeline(device: &wgpu::Device, spec: Spec) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(spec.label),
        layout: spec.layout,
        vertex: wgpu::VertexState {
            module: spec.module,
            entry_point: Some(spec.vertex),
            compilation_options: Default::default(),
            buffers: spec.buffers,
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
// Specialize once per set of relative colors. Ordinary themes use the
// original static shaders. Neither path adds a pass or a per-frame upload.
#[derive(Default)]
struct Ink {
    #[cfg(not(feature = "webgl"))]
    custom: Option<Box<CustomInk>>,
}

#[cfg(not(feature = "webgl"))]
struct CustomInk {
    #[cfg(target_arch = "wasm32")]
    transforms: String,
    quad: String,
    #[cfg(target_arch = "wasm32")]
    glow: String,
}

#[cfg(not(feature = "webgl"))]
impl Ink {
    fn quad(&self) -> &str {
        self.custom.as_ref().map_or(QUAD_SHADER, |ink| &ink.quad)
    }

    #[cfg(target_arch = "wasm32")]
    fn glow(&self) -> &str {
        self.custom.as_ref().map_or(glow::SHADER, |ink| &ink.glow)
    }

    #[cfg(target_arch = "wasm32")]
    fn update(&mut self, transforms: &str) -> bool {
        if self.custom.as_ref().map_or("", |ink| ink.transforms.as_str()) == transforms {
            return false;
        }
        self.custom = (!transforms.is_empty()).then(|| {
            let specialize = |shader: &str| {
                let mut source = shader.replace("// relative video", transforms);
                source.push_str(include_str!("../shaders/color.wgsl"));
                source
            };
            Box::new(CustomInk {
                transforms: transforms.to_owned(),
                quad: specialize(QUAD_SHADER),
                glow: specialize(glow::SHADER),
            })
        });
        true
    }
}

fn quad_pipelines(
    _ink: &Ink,
    device: &wgpu::Device,
    group: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
    atlas_format: wgpu::TextureFormat,
    affine: bool,
) -> [wgpu::RenderPipeline; 3] {
    let vertex = if affine { "vs_affine" } else { "vs_main" };
    let quad_module = &device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("quad"),
        #[cfg(not(feature = "webgl"))]
        source: wgpu::ShaderSource::Wgsl(_ink.quad().into()),
        #[cfg(feature = "webgl")]
        source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(postcard::from_bytes(QUAD_SHADER).unwrap())),
    });
    let quad_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("quad"),
        bind_group_layouts: &[Some(group)],
        immediate_size: 0,
    });
    let over = Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
    const QUAD: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
        1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4
    ];

    let quad_buffers = [Some(wgpu::VertexBufferLayout {
        array_stride: QUAD_BYTES,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &QUAD,
    })];
    let quad_pipeline = |label, format, vertex, fragment| {
        render_pipeline(
            device,
            Spec {
                label,
                layout: Some(&quad_pipeline_layout),
                module: quad_module,
                vertex,
                fragment,
                buffers: &quad_buffers,
                strip: true,
                format,
                blend: over,
            },
        )
    };
    let quad_to_canvas = quad_pipeline("quads onto the canvas", format, vertex, "fs_main");
    let text_to_canvas = quad_pipeline("text onto the canvas", format, "vs_text", "fs_text");
    let quad_to_atlas = quad_pipeline("quads into the atlas", atlas_format, vertex, "fs_main");

    [quad_to_canvas, text_to_canvas, quad_to_atlas]
}
impl Context {
    fn new(connected: Connected, #[cfg(target_arch = "wasm32")] wake: Rc<dyn Fn()>) -> Result<Context, String> {
        let Connected {
            instance,
            adapter,
            device,
            queue,
            #[cfg(target_arch = "wasm32")]
            surface,
            #[cfg(target_arch = "wasm32")]
            owner,
        } = connected;
        #[cfg(not(target_arch = "wasm32"))]
        let format = wgpu::TextureFormat::Rgba8Unorm;
        #[cfg(target_arch = "wasm32")]
        let (caps, format, config) = {
            owner.listen(&wake);
            let caps = surface.get_capabilities(&adapter);
            // The shaders blend in the colours' own values, as the page does, not in linear light. The
            // browser's preferred format comes first: on Chrome with Vulkan, where that is RGBA, a BGRA
            // canvas is cheaper to draw into but costs more GPU overall, converted when it is shown.
            let format = caps
                .formats
                .iter()
                .copied()
                .find(|f| !f.has_srgb_suffix())
                .or_else(|| caps.formats.first().map(|f| f.remove_srgb_suffix()))
                .ok_or("the canvas offers no format")?;
            let alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::PreMultiplied) {
                wgpu::CompositeAlphaMode::PreMultiplied
            } else {
                wgpu::CompositeAlphaMode::Auto
            };
            let mut config = surface.get_default_config(&adapter, 1, 1).ok_or("the canvas cannot be drawn on")?;
            config.format = format;
            config.alpha_mode = alpha_mode;
            config.present_mode = wgpu::PresentMode::Fifo;
            config.view_formats = Vec::new();
            (caps, format, config)
        };

        let texture_records = cfg!(feature = "webgl");
        let half = adapter.get_texture_format_features(wgpu::TextureFormat::Rgba16Float);
        let half_float =
            half.allowed_usages.contains(wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING)
                && half
                    .flags
                    .contains(wgpu::TextureFormatFeatureFlags::FILTERABLE | wgpu::TextureFormatFeatureFlags::BLENDABLE);
        let atlas_format = if half_float { wgpu::TextureFormat::Rgba16Float } else { wgpu::TextureFormat::Rgba8Unorm };
        #[cfg(feature = "webgl")]
        let glow = None;
        #[cfg(not(feature = "webgl"))]
        let glow = (half_float && half.allowed_usages.contains(wgpu::TextureUsages::STORAGE_BINDING))
            .then(|| glow::pipeline(&device, glow::SHADER));

        let texture_entry = |binding: u32, dimension: wgpu::TextureViewDimension| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: dimension,
                multisampled: false,
            },
            count: None,
        };
        // The text vertex shader normalizes texel coordinates at each corner.
        let quad_texture = |binding, dimension| wgpu::BindGroupLayoutEntry {
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ..texture_entry(binding, dimension)
        };
        let sampler_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let globals_entry = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(GLOBALS_BYTES),
            },
            count: None,
        };
        let quad_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("quad"),
            entries: &[
                globals_entry,
                quad_texture(1, wgpu::TextureViewDimension::D2Array),
                sampler_entry(2),
                quad_texture(3, wgpu::TextureViewDimension::D2),
                sampler_entry(4),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(48),
                    },
                    count: None,
                },
            ],
        });
        let blur_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("blur"),
            entries: &[globals_entry, texture_entry(1, wgpu::TextureViewDimension::D2), sampler_entry(2)],
        });
        let module = |label: &'static str, source| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                #[cfg(not(feature = "webgl"))]
                source: wgpu::ShaderSource::Wgsl(std::borrow::Cow::Borrowed(source)),
                #[cfg(feature = "webgl")]
                source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(postcard::from_bytes(source).unwrap())),
            })
        };

        let blur_module = module("blur", BLUR_SHADER);
        let pages_module = module("pages", PAGES_SHADER);
        let layout = |label: &'static str, group: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(group)],
                immediate_size: 0,
            })
        };

        let blur_pipeline_layout = layout("blur", &blur_layout);
        const REGION: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![1 => Float32x4, 2 => Float32x4];
        let instances = |stride: u64, attributes: &'static [wgpu::VertexAttribute]| wgpu::VertexBufferLayout {
            array_stride: stride,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes,
        };
        let pipeline = |spec| render_pipeline(&device, spec);
        let region_buffers = [Some(instances(REGION_BYTES, &REGION))];

        let [quad_to_canvas, text_to_canvas, quad_to_atlas] =
            quad_pipelines(&Ink::default(), &device, &quad_layout, format, atlas_format, false);
        let blur_pipeline = |label, fragment| {
            pipeline(Spec {
                label,
                layout: Some(&blur_pipeline_layout),
                module: &blur_module,
                vertex: "vs_main",
                fragment,
                buffers: &region_buffers,
                strip: true,
                format: atlas_format,
                blend: None,
            })
        };
        let blur = blur_pipeline("blur", "fs_main");
        let clear_blur = blur_pipeline("clear blur regions", "fs_clear");
        let page_pipelines = {
            let inputs = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("glyph records"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: if texture_records {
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
            });
            // Coverage is additive, including across overlapping glyphs. Use
            // source alpha as the destination factor so a draw can also
            // clear a cell or replace a single glyph in place.
            let add = wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::SrcAlpha,
                operation: wgpu::BlendOperation::Add,
            };
            let glyph_layout = layout("glyphs", &inputs);
            let glyph_module = module("glyphs", GLYPH_SHADER);
            [wgpu::TextureFormat::R8Unorm, wgpu::TextureFormat::Rgba8Unorm].map(|format| PagePipelines {
                format,
                glyphs: pipeline(Spec {
                    label: "glyph masks",
                    layout: Some(&glyph_layout),
                    module: &glyph_module,
                    vertex: "vs_main",
                    fragment: "fs_main",
                    buffers: &[],
                    strip: true,
                    format,
                    blend: Some(wgpu::BlendState { color: add, alpha: add }),
                }),
                downsample: pipeline(Spec {
                    label: "a line's mip levels",
                    layout: None,
                    module: &pages_module,
                    vertex: "vs_main",
                    fragment: "fs_downsample",
                    buffers: &[],
                    strip: false,
                    format,
                    blend: None,
                }),
            })
        };

        let sampler = |label: &'static str, mipmaps: wgpu::MipmapFilterMode| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some(label),
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: mipmaps,
                ..Default::default()
            })
        };
        let line_sampler = sampler("line pages", wgpu::MipmapFilterMode::Linear);
        let blur_sampler = sampler("blur atlas", wgpu::MipmapFilterMode::Nearest);
        let empty_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("no atlas"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2),
        });
        let empty = empty_texture.create_view(&Default::default());

        Ok(Context {
            instances: Stream::new(&device, "instances", 512 * QUAD_BYTES),
            upload: Vec::new(),
            #[cfg(target_arch = "wasm32")]
            kept: rows::Ends::default(),
            shown: Vec::new(),
            #[cfg(target_arch = "wasm32")]
            patches: Vec::new(),
            #[cfg(target_arch = "wasm32")]
            split: Split::default(),
            #[cfg(target_arch = "wasm32")]
            strips: Vec::new(),
            #[cfg(target_arch = "wasm32")]
            window: None,
            #[cfg(all(target_arch = "wasm32", not(feature = "webgl")))]
            commands: commands::Targets::default(),
            shown_atlas: None,
            ink: Ink::default(),
            #[cfg(target_arch = "wasm32")]
            palette: owner.palette.clone(),
            #[cfg(target_arch = "wasm32")]
            palette_generation: 0,
            palette_dirty: false,
            #[cfg(not(target_arch = "wasm32"))]
            palette: palette_buffer(&device),
            canvas_globals: Globals::new(&device, "canvas globals"),
            atlas_globals: Globals::new(&device, "atlas globals"),
            max_texture_size: device.limits().max_texture_dimension_2d,
            timestamps: device.features().contains(wgpu::Features::TIMESTAMP_QUERY),
            #[cfg(not(target_arch = "wasm32"))]
            output: None,
            #[cfg(not(target_arch = "wasm32"))]
            config: OutputSize::default(),
            _instance: instance,
            device,
            queue,
            #[cfg(target_arch = "wasm32")]
            surface,
            #[cfg(target_arch = "wasm32")]
            config,
            affine: false,
            sdr_format: format,
            #[cfg(target_arch = "wasm32")]
            can_hdr: half_float
                && caps
                    .color_spaces(wgpu::TextureFormat::Rgba16Float)
                    .contains(wgpu::SurfaceColorSpaces::EXTENDED_SRGB),
            configured: false,
            #[cfg(target_arch = "wasm32")]
            owner,
            quad_layout,
            blur_layout,
            quad_to_canvas,
            text_to_canvas,
            quad_to_atlas,
            blur,
            clear_blur,
            glow,
            glow_target: None,
            tiled: false,
            blur_cache: BlurCache::default(),
            page_pipelines,
            glyph_data: None,
            geometry: Default::default(),
            lines: Vec::new(),
            line_sampler,
            blur_sampler,
            empty,
            _empty_texture: empty_texture,
            atlas_format,
            pages: None,
            atlas: None,
            bindings: Bindings::default(),
            timer: None,
        })
    }

    /// An array texture for the pages, `layers` deep, with its mip levels and the views and bind
    /// groups that keep them.
    fn page_texture(
        &self,
        width: u32,
        height: u32,
        layers: u32,
        pipelines: &PagePipelines,
    ) -> (wgpu::Texture, PageViews) {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("line pages"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: layers },
            mip_level_count: PAGE_LEVELS,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: pipelines.format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            // Bind even a single layer as a texture array.
            texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2Array),
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("line pages"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let targets = (0..layers)
            .map(|layer| {
                (0..PAGE_LEVELS)
                    .map(|level| {
                        texture.create_view(&wgpu::TextureViewDescriptor {
                            label: Some("line page level"),
                            dimension: Some(wgpu::TextureViewDimension::D2),
                            base_mip_level: level,
                            mip_level_count: Some(1),
                            base_array_layer: layer,
                            array_layer_count: Some(1),
                            ..Default::default()
                        })
                    })
                    .collect()
            })
            .collect();
        let finer = (0..PAGE_LEVELS - 1)
            .map(|level| {
                let view = texture.create_view(&wgpu::TextureViewDescriptor {
                    label: Some("line pages level"),
                    dimension: Some(wgpu::TextureViewDimension::D2Array),
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    ..Default::default()
                });
                self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("line pages level"),
                    layout: &pipelines.downsample.get_bind_group_layout(0),
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    }],
                })
            })
            .collect();
        (texture, PageViews { view, targets, finer })
    }

    fn create_pages(&self, width: u32, height: u32, generation: u32, sampled: bool) -> Pages {
        let pipelines = self.page_pipelines[usize::from(sampled)].clone();
        let (texture, views) = self.page_texture(width, height, 1, &pipelines);
        let PageViews { view, targets, finer } = views;
        Pages {
            pipelines,
            mips: Vec::new(),
            texture,
            view,
            targets,
            finer,
            shelves: Shelves::new(width, height, 1),
            generation,
        }
    }

    /// Doubles the pages' layers, keeping every line where it is, mip levels and all.
    fn grow_pages(&mut self) -> Option<()> {
        self.flush_records();
        let old = self.pages.as_ref()?;
        let (width, height, count) = (old.shelves.width, old.shelves.height, old.shelves.layers.len() as u32);
        if count >= MAX_LAYERS {
            return None;
        }
        let layers = (count * 2).min(MAX_LAYERS);
        let (texture, views) = self.page_texture(width, height, layers, &old.pipelines);
        let mut encoder = self.device.create_command_encoder(&Default::default());
        for level in 0..PAGE_LEVELS {
            let at = |texture| wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: level,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            };
            encoder.copy_texture_to_texture(
                at(&old.texture),
                at(&texture),
                wgpu::Extent3d { width: width >> level, height: height >> level, depth_or_array_layers: count },
            );
        }
        self.queue.submit([encoder.finish()]);
        let old = self.pages.take().unwrap();
        let mut shelves = old.shelves;
        shelves.add_layers(layers - count);
        let PageViews { view, targets, finer } = views;
        self.pages = Some(Pages { texture, view, targets, finer, shelves, ..old });
        self.bindings = Bindings::default();
        Some(())
    }

    /// Preserve ordering before a page copy, a CPU upload or a bounded batch rollover.
    fn flush_records(&mut self) {
        if !self.lines.is_empty() {
            let mut encoder = self.device.create_command_encoder(&Default::default());
            self.record_masks(&mut encoder);
            self.queue.submit([encoder.finish()]);
        }
    }

    /// Write all records once. Render consecutive lines on the same page layer in
    /// one pass, retaining clear/draw order for shelf allocations reused in this frame.
    fn record_masks(&mut self, encoder: &mut wgpu::CommandEncoder) {
        if self.lines.is_empty() {
            return;
        }
        let pages = self.pages.as_ref().unwrap();
        if cfg!(feature = "webgl") {
            let line = &self.lines[0];
            let width = 1024;
            let height = self.geometry.pending.len().div_ceil(width);
            self.geometry.pending.resize(width * height, [0; 4]);
            let size = wgpu::Extent3d { width: width as u32, height: height as u32, depth_or_array_layers: 1 };
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("glyph records"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba32Uint,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            self.queue.write_texture(
                texture.as_image_copy(),
                as_bytes(&self.geometry.pending),
                wgpu::TexelCopyBufferLayout { bytes_per_row: Some(size.width * 16), ..Default::default() },
                size,
            );
            let group = Self::bind_group(
                &self.device,
                "glyph records",
                &pages.pipelines.glyphs.get_bind_group_layout(0),
                [wgpu::BindingResource::TextureView(&texture.create_view(&Default::default()))],
            );
            let mut pass = render_pass(encoder, &pages.targets[line.layer as usize][0], None, None);
            pass.set_pipeline(&pages.pipelines.glyphs);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..4, line.instances.clone());
            self.geometry.clear();
            self.lines.clear();
            return;
        }
        let bytes = as_bytes(&self.geometry.pending);
        let size = bytes.len() as u64;
        if self.glyph_data.as_ref().is_none_or(|(buffer, _)| buffer.size() < size) {
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("glyph records"),
                size: size.next_power_of_two().max(crate::raster::Geometry::CAPACITY as u64),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("glyph records"),
                layout: &pages.pipelines.glyphs.get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }],
            });
            self.glyph_data = Some((buffer, group));
        }
        let (buffer, group) = self.glyph_data.as_ref().unwrap();
        self.queue.write_buffer(buffer, 0, bytes);

        let mut i = 0;
        while i < self.lines.len() {
            let layer = self.lines[i].layer;
            let mut pass = render_pass(
                encoder,
                &pages.targets[layer as usize][0],
                None,
                self.timer.as_ref().and_then(|t| t.writes(false)),
            );
            pass.set_pipeline(&pages.pipelines.glyphs);
            pass.set_bind_group(0, group, &[]);
            while i < self.lines.len() && self.lines[i].layer == layer {
                pass.draw(0..4, self.lines[i].instances.clone());
                i += 1;
            }
        }
        self.geometry.clear();
        self.lines.clear();
    }

    fn queue_masks(
        &mut self,
        data: crate::raster::Batch,
        layer: u32,
        at: (u32, u32),
        held: (u32, u32),
        edits: Vec<crate::raster::MaskEdit>,
    ) {
        let full = [crate::raster::MaskEdit { rect: [0, 0, held.0, held.1], clear: true }];
        let edits = if edits.is_empty() { &full[..] } else { &edits };
        if cfg!(feature = "webgl") || !self.geometry.fits(&data, edits.len()) {
            self.flush_records();
        }
        let pages = self.pages.as_ref().unwrap();
        let instances = self.geometry.append(&data, at, (pages.shelves.width, pages.shelves.height), edits);
        self.lines.push(MaskLine { layer, instances });
    }

    /// Writes a rasterized line into its space in the pages: clears the space, margin included, as
    /// it may hold a line released earlier. The first blur that needs a smaller level builds it.
    fn place_line(&mut self, source: Pixels, layer: u32, at: (u32, u32), held: (u32, u32)) {
        if let Pixels::Outlines(data, ..) = source {
            self.queue_masks(data, layer, at, held, Vec::new());
            return;
        }
        self.flush_records();
        let Some(pages) = self.pages.as_ref() else { return };
        let (width, height) = source.size();
        let Pixels::Rgba(mut pixels, ..) = source else { unreachable!() };
        let stride = pages.pipelines.stride();
        pad_rows(&mut pixels, (width, height), held, stride);
        let (width, height) = held;
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &pages.texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x: at.0, y: at.1, z: layer },
                aspect: wgpu::TextureAspect::All,
            },
            &pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * stride),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
    }

    fn prepare_mips(&mut self, encoder: &mut wgpu::CommandEncoder) {
        let Some(pages) = self.pages.as_mut() else { return };
        // Complete each level before sampling it. Consecutive lines that
        // target the same layer can share the attachment and pipeline.
        let last = pages.mips.iter().filter(|line| line.ready < line.wanted).map(|line| line.wanted).max().unwrap_or(0);
        for level in 1..=last {
            let mut lines = pages.mips.iter_mut().filter(|line| line.ready < level && line.wanted >= level).peekable();
            while let Some(first) = lines.peek() {
                let layer = first.layer;
                let mut pass = render_pass(
                    encoder,
                    &pages.targets[layer as usize][level as usize],
                    None,
                    self.timer.as_ref().and_then(|t| t.writes(false)),
                );
                pass.set_pipeline(&pages.pipelines.downsample);
                pass.set_bind_group(0, &pages.finer[level as usize - 1], &[]);
                while let Some(line) = lines.next_if(|line| line.layer == layer) {
                    let [x, y, width, height] = line.scissor(level);
                    pass.set_scissor_rect(x, y, width, height);
                    pass.draw(0..3, layer..layer + 1);
                    line.ready = level;
                }
            }
        }
    }

    /// The atlas size that holds `width` x `height` texels, never smaller than it already is.
    fn atlas_size_for(&self, width: u32, height: u32) -> (u32, u32) {
        let (w0, h0) = self.atlas.as_ref().map(|a| (a.width, a.height)).unwrap_or((256, 256));
        (w0.max(width.next_power_of_two()).min(MAX_ATLAS), h0.max(height.next_power_of_two()).min(MAX_ATLAS))
    }

    fn create_atlas(&self, width: u32, height: u32) -> Atlas {
        let make = || {
            self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("blur atlas"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.atlas_format,
                // Small glows are copied in. A compute pass could write them here
                // directly, but storage usage costs the texture its compression.
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2),
            })
        };
        let textures = [make(), make()];
        let views = [textures[0].create_view(&Default::default()), textures[1].create_view(&Default::default())];
        Atlas { textures, views, width, height }
    }

    fn bind_group<const N: usize>(
        device: &wgpu::Device,
        label: &str,
        layout: &wgpu::BindGroupLayout,
        resources: [wgpu::BindingResource<'_>; N],
    ) -> wgpu::BindGroup {
        let entries = std::array::from_fn::<_, N, _>(|i| wgpu::BindGroupEntry {
            binding: i as u32,
            resource: resources[i].clone(),
        });
        device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some(label), layout, entries: &entries })
    }

    fn atlas_views<'a>(atlas: &'a Option<Atlas>, empty: &'a wgpu::TextureView) -> [&'a wgpu::TextureView; 2] {
        atlas.as_ref().map_or([empty; 2], |atlas| atlas.views.each_ref())
    }

    /// Makes the bind groups that are missing, for what there is.
    fn bind(&mut self) {
        let Some(pages) = self.pages.as_ref() else { return };
        let quad = |globals: &wgpu::Buffer, atlas: &wgpu::TextureView| {
            Self::bind_group(
                &self.device,
                "quads",
                &self.quad_layout,
                [
                    globals.as_entire_binding(),
                    wgpu::BindingResource::TextureView(&pages.view),
                    wgpu::BindingResource::Sampler(&self.line_sampler),
                    wgpu::BindingResource::TextureView(atlas),
                    wgpu::BindingResource::Sampler(&self.blur_sampler),
                    self.palette.as_entire_binding(),
                ],
            )
        };
        let [atlas, _] = Self::atlas_views(&self.atlas, &self.empty);
        let result = if self.tiled { &self.glow_target.as_ref().unwrap().view } else { atlas };
        if self.bindings.canvas.is_none() {
            self.bindings.canvas = Some(quad(&self.canvas_globals.buffer, result));
        }
        #[cfg(target_arch = "wasm32")]
        for strip in &self.strips[self.bindings.strips.len()..] {
            self.bindings.strips.push(quad(&strip.globals.buffer, result));
        }
        if self.bindings.jobs.is_none() {
            // Not the atlas, which the jobs are drawn into.
            self.bindings.jobs = Some(quad(&self.atlas_globals.buffer, &self.empty));
        }
        if let (None, Some(Atlas { views, .. })) = (&self.bindings.blur, &self.atlas) {
            let blur = |source: &wgpu::TextureView| {
                Self::bind_group(
                    &self.device,
                    "blur",
                    &self.blur_layout,
                    [
                        self.atlas_globals.buffer.as_entire_binding(),
                        wgpu::BindingResource::TextureView(source),
                        wgpu::BindingResource::Sampler(&self.blur_sampler),
                    ],
                )
            };
            self.bindings.blur = Some([blur(&views[0]), blur(&views[1])]);
        }
    }
}

/// Replace old pixels in the allocation's margins in the same upload. Copy
/// bottom up so widening a row never overwrites unread source data.
fn pad_rows(pixels: &mut Vec<u8>, size: (u32, u32), held: (u32, u32), stride: u32) {
    if stride == 1 {
        // CPU fallbacks (e.g. instrumental notes) supply RGBA. Compact
        // first so no leftover channels appear in the padding below.
        for i in 0..pixels.len() / 4 {
            pixels[i] = pixels[i * 4];
        }
        pixels.truncate(pixels.len() / 4);
    }
    let src = (size.0 * stride) as usize;
    let dst = (held.0 * stride) as usize;
    pixels.resize(dst * held.1 as usize, 0);
    for row in (0..size.1 as usize).rev() {
        pixels.copy_within(row * src..(row + 1) * src, row * dst);
        pixels[row * dst + src..(row + 1) * dst].fill(0);
    }
}

/// A rasterized line's pixels, premultiplied as the quads expect.
///
/// The views `Pages` keeps of its texture.
struct PageViews {
    view: wgpu::TextureView,
    targets: Vec<Vec<wgpu::TextureView>>,
    finer: Vec<wgpu::BindGroup>,
}

/// A render pass into `target`: cleared to transparent with `clear`, or drawn over as it is.
fn render_pass<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    clear: Option<wgpu::Color>,
    timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
) -> wgpu::RenderPass<'e> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: None,
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: clear.map(wgpu::LoadOp::Clear).unwrap_or(wgpu::LoadOp::Load),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

#[cfg(target_arch = "wasm32")]
fn extended_canvas(canvas: &HtmlCanvasElement) -> bool {
    use crate::dom::get;
    use wasm_bindgen::JsCast;
    let Ok(Some(context)) = canvas.get_context("webgpu") else { return false };
    let Ok(read) = get(&context, "getConfiguration").dyn_into::<js_sys::Function>() else { return false };
    let Ok(config) = read.call0(&context) else { return false };
    get(&config, "colorSpace") == "srgb"
        && get(&config, "format") == "rgba16float"
        && get(&get(&config, "toneMapping"), "mode") == "extended"
}

impl Gpu {
    /// A GPU side for `canvas`, with no device yet: `start` asks for one.
    pub fn new(#[cfg(target_arch = "wasm32")] canvas: &HtmlCanvasElement) -> Result<Gpu, String> {
        Ok(Gpu {
            drawn: 0,
            uploads: 0,
            glyph_instances: 0,
            fade: Fade::default(),
            #[cfg(target_arch = "wasm32")]
            canvas: canvas.clone(),
            context: None,
            #[cfg(target_arch = "wasm32")]
            connecting: None,
            #[cfg(target_arch = "wasm32")]
            preference: wgpu::PowerPreference::LowPower,
            #[cfg(target_arch = "wasm32")]
            wake: None,
            canvas_px: (1, 1),
            canvas_css: (1.0, 1.0),
            skip: 0,
            #[cfg(target_arch = "wasm32")]
            column_step: 0,
            #[cfg(target_arch = "wasm32")]
            stage: false,
            #[cfg(target_arch = "wasm32")]
            single_canvas: cfg!(feature = "webgl"),
            pages_wanted: None,
            sampled_masks: false,
            affine: false,
            pages_generation: 0,
            reset_wanted: false,
            profiling: false,
            changed: true,
        })
    }

    /// Asks for a device. `wake` is called when it arrives, fails to, or is lost, and should lead to
    /// a frame, which calls `poll`.
    #[cfg(target_arch = "wasm32")]
    pub fn start(&mut self, wake: Rc<dyn Fn()>) {
        self.wake = Some(wake);
        self.connect();
    }

    #[cfg(target_arch = "wasm32")]
    fn connect(&mut self) {
        let Some(wake) = self.wake.clone() else { return };
        let slot: Connection = Rc::default();
        self.connecting = Some(slot.clone());
        let canvas = self.canvas.clone();
        let preference = self.preference;
        wasm_bindgen_futures::spawn_local(async move {
            let result = connect(canvas, wake.clone(), preference).await;
            *slot.borrow_mut() = Some(result);
            wake();
        });
    }

    /// Takes in a device that has arrived, and replaces one that was lost. Returns, once, why there
    /// is no device to be had.
    #[cfg(target_arch = "wasm32")]
    pub fn poll(&mut self) -> Option<String> {
        if let Some(fault) = self.context.as_ref().and_then(|c| c.owner.fault.get()) {
            self.context = None;
            self.reset_wanted = true;
            // Recreating the same device cannot fix incompatible external
            // images. A preference is only a hint, so bound the retry even
            // if the browser returns the same adapter both times.
            if fault == DeviceFault::CanvasImport {
                if self.preference == wgpu::PowerPreference::HighPerformance {
                    return Some("WebGPU could not import the canvas with either GPU preference".to_string());
                }
                self.preference = wgpu::PowerPreference::HighPerformance;
            }
            self.connect();
        }
        let arrived = self.connecting.as_ref().and_then(|slot| slot.borrow_mut().take())?;
        self.connecting = None;
        match arrived {
            Ok(mut context) => {
                let top = self.skipped_css();
                context.canvas_globals.write(&context.queue, self.canvas_css, &self.fade, top, self.canvas_css.1 - top);
                if self.profiling && context.timestamps {
                    context.timer = Some(Timer::new(&context.device));
                }
                self.context = Some(context);
                None
            }
            Err(message) => Some(message),
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn last_scene(&self) -> &[Quad] {
        &self.context.as_ref().unwrap().shown
    }

    #[cfg(target_arch = "wasm32")]
    pub fn kept_edges(&mut self, prefix: usize, suffix: usize) {
        self.context.as_mut().unwrap().kept = rows::Ends::new(prefix, suffix);
    }

    /// A failed acquisition, fresh surface or pending upload needs a real draw.
    #[cfg(target_arch = "wasm32")]
    pub fn can_hold(&self) -> bool {
        !self.changed
            && !self.needs_page_reset()
            && self
                .context
                .as_ref()
                .is_some_and(|c| c.configured && !c.palette_dirty && c.lines.is_empty() && c.patches.is_empty())
    }

    /// Whether there is a device to draw with.
    pub fn is_ready(&self) -> bool {
        self.context.is_some()
    }

    pub fn backend(&self) -> Option<&'static str> {
        #[cfg(target_arch = "wasm32")]
        if cfg!(feature = "webgl") {
            return self.is_ready().then_some("webgl2");
        }
        self.is_ready().then_some("webgpu")
    }

    #[cfg(target_arch = "wasm32")]
    pub fn hdr(&self) -> bool {
        self.context.as_ref().is_some_and(|c| c.config.color_space == wgpu::SurfaceColorSpace::ExtendedSrgb)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn hdr(&self) -> bool {
        self.context.as_ref().is_some_and(|c| c.config.hdr)
    }

    /// Use the preferred 8-bit canvas unless both the theme and the display
    /// request HDR. Some browsers silently ignore the toneMapping dictionary.
    /// Verify it before painting any extended colours, once per switch.
    #[cfg(target_arch = "wasm32")]
    pub fn set_hdr(&mut self, requested: bool) {
        let Some(c) = self.context.as_mut() else { return };
        let hdr = requested && c.can_hdr;
        if hdr == (c.config.color_space == wgpu::SurfaceColorSpace::ExtendedSrgb) {
            return;
        }
        self.changed = true;
        if hdr {
            (c.config.width, c.config.height) = (self.canvas_px.0, self.canvas_px.1 - self.skip);
            if shared::configure_hdr(&c.surface, &c.device, &mut c.config, &self.canvas) {
                c.configured = true;
                self.set_color_range(true);
                return;
            }
            c.can_hdr = false;
        }
        c.config.format = c.sdr_format;
        c.config.color_space = wgpu::SurfaceColorSpace::Srgb;
        c.configured = false;
        self.set_color_range(false);
    }

    fn set_color_range(&mut self, hdr: bool) {
        self.fade.hdr = hdr;
        self.update_atlas_colors();
        self.update_canvas_globals();
    }

    pub fn packing_width(&self) -> u32 {
        self.context.as_ref().map_or(4096, |c| c.pages.as_ref().map_or(c.max_texture_size, |p| p.shelves.width))
            - PAGE_ALIGN
    }
    #[cfg(target_arch = "wasm32")]
    pub fn palette_change(&mut self) -> Option<bool> {
        let context = self.context.as_mut()?;
        let generation = context.owner.generation.get();
        if context.palette_generation == generation {
            return None;
        }
        context.palette_generation = generation;
        Some(context.owner.video.get())
    }

    // The swatch buffer changed, even though the instance bytes did not.
    // Keep the static rows eligible for reuse on this presentation.
    #[cfg(target_arch = "wasm32")]
    pub fn redraw_palette(&mut self) {
        if let Some(context) = self.context.as_mut() {
            context.palette_dirty = true;
        }
    }

    pub fn redraw(&mut self) {
        self.changed = true;
    }
    /// CSS masks move with the whole lyric stack, including the offscreen rows.
    pub fn set_mask_region(&mut self, mut stops: [f32; 20], offset: f32, height: f32) {
        for pair in stops.as_chunks_mut::<2>().0 {
            pair[0] = (pair[0] * height - offset) / self.canvas_css.1.max(1.);
        }
        if self.fade.mask != Some(stops) {
            self.fade.mask = Some(stops);
            self.update_canvas_globals();
        }
    }

    pub fn set_fade(&mut self, top: (f32, f32), bottom: (f32, f32), mask: Option<[f32; 20]>, edge: Option<[f32; 4]>) {
        self.fade.edges = [top, bottom];
        self.fade.mask = mask;
        let edge = edge.unwrap_or_default();
        if self.fade.edge_color != edge {
            self.fade.edge_color = edge;
            self.update_atlas_colors();
        }
        self.update_canvas_globals();
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn resize(&mut self, css_width: f32, css_height: f32, dpr: f32) {
        let size = ((css_width * dpr).round().max(1.) as u32, (css_height * dpr).round().max(1.) as u32);
        let css = (css_width.max(1.), css_height.max(1.));
        if size != self.canvas_px || css != self.canvas_css {
            self.canvas_px = size;
            self.canvas_css = css;
            self.update_canvas_globals();
        }
    }

    fn skipped_css(&self) -> f32 {
        self.skip as f32 * self.canvas_css.1 / self.canvas_px.1 as f32
    }

    fn update_atlas_colors(&mut self) {
        if let Some(c) = self.context.as_mut() {
            c.shown_atlas = None;
            if let Some(a) = &c.atlas {
                c.atlas_globals.write(
                    &c.queue,
                    (a.width as f32, a.height as f32),
                    &self.fade.for_atlas(),
                    0.,
                    a.height as f32,
                );
            }
        }
    }

    fn update_canvas_globals(&mut self) {
        let top = self.skipped_css();
        if let Some(c) = self.context.as_mut() {
            c.canvas_globals.write(&c.queue, self.canvas_css, &self.fade, top, self.canvas_css.1 - top);
        }
        self.changed = true;
    }

    /// Copies a rasterized line into the pages. None when it does not fit: too large for the pages,
    /// which `needs_page_reset` then reports, or no room left in them; or when there is no device.
    pub fn upload_line(&mut self, source: Pixels) -> Option<LineTexture> {
        let context = self.context.as_mut()?;
        let (width, height) = source.size();
        if width == 0 || height == 0 {
            return None;
        }
        let held = (align(width + PAGE_ALIGN), align(height + PAGE_ALIGN));
        if context.pages.is_none() {
            // Wide enough for any line of this canvas, and a few lines tall.
            let wanted = self.pages_wanted.take().unwrap_or((0, 0));
            let max = context.max_texture_size;
            let side = |at_least: u32| align(at_least.max(MIN_PAGE_SIDE)).min(max);
            let page_width = side(held.0.max(wanted.0).max(self.canvas_px.0 * 5 / 4));
            let page_height = side(held.1.max(wanted.1));
            self.pages_generation += 1;
            context.pages =
                Some(context.create_pages(page_width, page_height, self.pages_generation, self.sampled_masks));
            context.bindings = Bindings::default();
        }
        let shelves = &context.pages.as_ref().unwrap().shelves;
        if held.0 > shelves.width || held.1 > shelves.height {
            if held.0 <= context.max_texture_size && held.1 <= context.max_texture_size {
                self.pages_wanted = Some((held.0.max(shelves.width), held.1.max(shelves.height)));
            }
            return None;
        }
        let place = match context.pages.as_mut().unwrap().shelves.allocate(held.0, held.1) {
            Some(place) => place,
            None => {
                context.grow_pages()?;
                context.pages.as_mut().unwrap().shelves.allocate(held.0, held.1)?
            }
        };
        let (layer, x, y) = place;
        if let Pixels::Outlines(batch, ..) = &source {
            self.glyph_instances += batch.len() as u64;
        }
        context.place_line(source, layer, (x, y), held);
        // A line can reuse the old shelf and UVs. Include the cleared
        // padding so even a quad sampling its edge gets redrawn.
        #[cfg(target_arch = "wasm32")]
        if !self.changed && !self.stage && !self.single_canvas {
            context.patches.push(Patch { layer, rect: [x, y, held.0, held.1] });
        } else {
            self.changed = true;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.changed = true;
        }
        self.uploads += 1;
        let upload = self.uploads;
        let pages = context.pages.as_mut().unwrap();
        pages.mips.push(LineMips {
            upload,
            layer,
            at: (x, y),
            held,
            ready: 0,
            wanted: 0,
            patch: [0; 4],
            patch_through: 0,
        });
        Some(LineTexture { layer, x, y, held, generation: pages.generation, width, height, upload })
    }

    /// A partial write keeps the shelf allocation but invalidates its derived
    /// mip levels and every blur that still names the previous upload.
    pub(crate) fn patch_line(
        &mut self,
        texture: &mut LineTexture,
        batch: crate::raster::Batch,
        edits: Vec<crate::raster::MaskEdit>,
    ) -> bool {
        let Some(context) = self.context.as_mut() else {
            return false;
        };
        let Some(pages) = context.pages.as_mut().filter(|p| p.generation == texture.generation) else {
            return false;
        };
        let Some(mip) = pages.mips.iter_mut().find(|m| m.upload == texture.upload) else {
            return false;
        };
        self.uploads += 1;
        texture.upload = self.uploads;
        // Use the actual cells, including any old ink cleared around the new glyph.
        // The union also covers non-adjacent edits on different shelves.
        for edit in &edits {
            let [x, y, w, h] = edit.rect;
            mip.update(texture.upload, (x, y), (w, h));
        }
        #[cfg(target_arch = "wasm32")]
        context.patches.extend(edits.iter().map(|edit| {
            let [x, y, w, h] = edit.rect;
            Patch { layer: texture.layer, rect: [texture.x + x, texture.y + y, w, h] }
        }));
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.changed = true;
        }
        self.glyph_instances += batch.len() as u64;
        context.queue_masks(batch, texture.layer, (texture.x, texture.y), texture.held, edits);
        true
    }

    /// A fresh variable weight often replaces a line before any blur samples it.
    /// Only downsample lines the current frame actually reads at a smaller size.
    pub fn require_mip(&mut self, upload: u64, level: u32) {
        let Some(pages) = self.context.as_mut().and_then(|c| c.pages.as_mut()) else { return };
        if let Some(line) = pages.mips.iter_mut().find(|line| line.upload == upload) {
            line.wanted = line.wanted.max(level.min(PAGE_LEVELS - 1));
        }
    }

    pub fn release(&mut self, texture: LineTexture) {
        let pages = self.context.as_mut().and_then(|c| c.pages.as_mut());
        if let Some(pages) = pages.filter(|p| p.generation == texture.generation) {
            if let Some(i) = pages.mips.iter().position(|line| line.upload == texture.upload) {
                pages.mips.swap_remove(i);
            }
            pages.shelves.free(texture.layer, texture.x, texture.y, texture.held.0);
        }
    }

    /// Whether every line must be placed again: one was too large for the pages, or the device that
    /// held them was lost. The renderer then releases every line and calls `reset_pages`, and the
    /// lines are drawn again into new ones.
    pub fn needs_page_reset(&self) -> bool {
        self.pages_wanted.is_some() || self.reset_wanted
    }

    #[cfg(all(target_arch = "wasm32", not(feature = "webgl")))]
    pub fn set_video_transforms(&mut self, transforms: &str) {
        let Some(c) = self.context.as_mut() else { return };
        if !c.ink.update(transforms) {
            return;
        }
        c.commands = commands::Targets::default();
        c.bindings = Bindings::default();
        c.blur_cache = BlurCache::default();
        if c.glow.is_some() {
            c.glow = Some(glow::pipeline(&c.device, c.ink.glow()));
        }
        [c.quad_to_canvas, c.text_to_canvas, c.quad_to_atlas] =
            quad_pipelines(&c.ink, &c.device, &c.quad_layout, c.sdr_format, c.atlas_format, c.affine);
        self.changed = true;
    }

    pub fn set_affine(&mut self, affine: bool) {
        self.affine = affine;
    }
    /// Return true if the caller must release resident lines. Rebuild them
    /// in the new format before drawing, including on a theme-only change.
    pub fn set_sampled_masks(&mut self, sampled: bool) -> bool {
        if self.sampled_masks == sampled {
            return false;
        }
        self.sampled_masks = sampled;
        self.reset_pages();
        true
    }

    pub fn reset_pages(&mut self) {
        self.reset_wanted = false;
        self.changed = true;
        if let Some(context) = self.context.as_mut() {
            context.pages = None;
            #[cfg(target_arch = "wasm32")]
            context.patches.clear();
            {
                context.lines.clear();
                context.geometry.clear();
            }
            context.bindings = Bindings::default();
        }
    }

    /// The bytes the line pages take, mip levels included.
    pub fn page_bytes(&self) -> usize {
        self.context
            .as_ref()
            .and_then(|c| c.pages.as_ref())
            .map(|p| {
                (p.shelves.width * p.shelves.height) as usize
                    * p.pipelines.stride() as usize
                    * p.shelves.layers.len()
                    * 4
                    / 3
            })
            .unwrap_or(0)
    }

    /// Turns GPU timing on or off. Returns whether the browser can time the GPU at all; before the
    /// device arrives that is not known yet, and timing starts with it where it can.
    pub fn set_profiling(&mut self, on: bool) -> bool {
        self.profiling = on;
        let Some(context) = self.context.as_mut() else { return true };
        if !on {
            context.timer = None;
            return true;
        }
        if context.timestamps && context.timer.is_none() {
            context.timer = Some(Timer::new(&context.device));
        }
        context.timestamps
    }

    /// The GPU milliseconds of each frame timed since the last call.
    pub fn take_gpu_samples(&mut self) -> Vec<f32> {
        let timer = self.context.as_ref().and_then(|c| c.timer.as_ref());
        timer.map(|t| std::mem::take(&mut t.timings.borrow_mut().samples)).unwrap_or_default()
    }

    /// Average GPU milliseconds per frame, while profiling.
    pub fn gpu_ms(&self) -> Option<f64> {
        let timer = self.context.as_ref().and_then(|c| c.timer.as_ref());
        timer.map(|t| t.timings.borrow().average_ms)
    }

    /// Draws a frame: `jobs` into the atlas, sized at least `atlas_used`, `regions` of it blurred,
    /// and `canvas` onto the canvas. A frame that would draw exactly what the canvas already shows is
    /// skipped, so a still view costs neither the GPU nor the browser's WebGPU calls anything.
    pub fn draw(
        &mut self,
        canvas: &[Quad],
        jobs: &[Quad],
        regions: &[BlurInput],
        atlas_used: (u32, u32),
        compact: bool,
    ) {
        #[cfg(target_arch = "wasm32")]
        self.fit_stage(canvas);
        let size = (self.canvas_px.0, self.canvas_px.1 - self.skip);
        let changed = self.changed;
        let Some(context) = self.context.as_mut() else { return };
        if self.affine != context.affine {
            [context.quad_to_canvas, context.text_to_canvas, context.quad_to_atlas] = quad_pipelines(
                &context.ink,
                &context.device,
                &context.quad_layout,
                context.sdr_format,
                context.atlas_format,
                self.affine,
            );
            context.affine = self.affine;
            #[cfg(all(target_arch = "wasm32", not(feature = "webgl")))]
            {
                context.commands = commands::Targets::default();
                context.bindings.commands = commands::Targets::default();
            }
        }
        #[cfg(target_arch = "wasm32")]
        let kept = std::mem::take(&mut context.kept);
        let has_jobs = !jobs.is_empty() && !regions.is_empty() && context.pages.is_some();
        // The glow texture has a fixed size independent of any large blur
        // rendered earlier. Seeking back always selects the same mip level.
        let video_edge = self.fade.edge_color[0] < 0.;
        let dynamic = |q: &Quad| q.lit[0] < 0. || q.unlit[0] < 0. || (video_edge && q.wave[1] > 0.);
        let tiled = has_jobs
            && context.glow.is_some()
            && atlas_used.0 <= glow::SIZE.width
            && atlas_used.1 <= glow::SIZE.height
            && glow::fits(regions, jobs, 0..regions.len());
        let atlas_size = has_jobs.then(|| {
            if tiled {
                (glow::SIZE.width, glow::SIZE.height)
            } else {
                context.atlas_size_for(atlas_used.0, atlas_used.1)
            }
        });
        let resized = atlas_size != context.shown_atlas || tiled != context.tiled;
        if changed || context.palette_dirty {
            for entry in &mut context.blur_cache.entries {
                if entry.quads.iter().any(dynamic) {
                    entry.quads.clear();
                }
            }
        }
        context.blur_cache.compare(regions, jobs, resized);
        let blurring = atlas_size.is_some() && !context.blur_cache.dirty.is_empty();
        let configured = context.configured && (context.config.width, context.config.height) == size;
        let comparable = configured && !changed;
        #[cfg(target_arch = "wasm32")]
        let comparable_pixels = context.patches.is_empty();
        #[cfg(not(target_arch = "wasm32"))]
        let comparable_pixels = true;
        #[cfg(target_arch = "wasm32")]
        let compare = || as_bytes::<_, u8>(kept.middle(canvas)) == as_bytes::<_, u8>(kept.middle(&context.shown));
        #[cfg(not(target_arch = "wasm32"))]
        let compare = || as_bytes::<_, u8>(canvas) == as_bytes::<_, u8>(&context.shown);
        if comparable
            && !resized
            && !context.palette_dirty
            && comparable_pixels
            && !blurring
            && context.lines.is_empty()
            && compare()
        {
            return;
        }
        if !configured {
            context.config.width = size.0;
            context.config.height = size.1;
            #[cfg(target_arch = "wasm32")]
            context.surface.configure(&context.device, &context.config);
            #[cfg(not(target_arch = "wasm32"))]
            {
                context.output = Some(context.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("Braccato output"),
                    size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: if context.config.hdr {
                        wgpu::TextureFormat::Rgba16Float
                    } else {
                        wgpu::TextureFormat::Rgba8Unorm
                    },
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::COPY_SRC
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                }));
            }
            context.configured = true;
        }
        #[cfg(target_arch = "wasm32")]
        let Some(frame) = context.acquire_surfaces(
            presentation::Viewport {
                source: &self.canvas,
                css: self.canvas_css,
                fade: &self.fade,
                step: self.column_step,
            },
            canvas,
            regions,
            comparable && !self.single_canvas && !self.stage,
            // Switching between compute and render-pass glows dirties the blur
            // regions, not the whole canvas. Include even retained rows in
            // the comparison so every quad sampling the new atlas is checked.
            if resized { rows::Ends::default() } else { kept },
        ) else {
            self.changed = true;
            return;
        };
        if tiled != context.tiled {
            context.tiled = tiled;
            context.bindings.canvas = None;
            #[cfg(target_arch = "wasm32")]
            {
                context.bindings.strips.clear();
            }
        }
        if let (false, Some((width, height))) = (tiled, atlas_size) {
            if context.atlas.as_ref().is_none_or(|a| a.width != width || a.height != height) {
                context.atlas = Some(context.create_atlas(width, height));
                context.atlas_globals.write(
                    &context.queue,
                    (width as f32, height as f32),
                    &self.fade.for_atlas(),
                    0.,
                    height as f32,
                );
                context.bindings = Bindings::default();
            }
        }
        // Store the complete scene for the next comparison. While the strips
        // stay put, the GPU only needs instances crossing the changing one.
        let scene = canvas;
        #[cfg(target_arch = "wasm32")]
        let canvas = frame.hidden.middle(canvas);
        // Only dirty regions need source quads and two blur instances.
        // Keep the comparison data until the swapchain image is acquired.
        let dirty = &context.blur_cache.dirty;
        let partial = dirty.len() < regions.len();
        let dirty_count = dirty.len() as u32;
        let mut upload = std::mem::take(&mut context.upload);
        upload.clear();
        let plain = compact && tiled && regions.iter().all(|r| r.region.params[0] <= 2.);
        let place = if tiled { glow::Place::Shown { plain } } else { glow::Place::Copied };
        // Which regions are dirty depends on the last frame, and the render
        // passes round differently. Offscreen, a frame has to be the same in
        // any order. The native tests still compare both.
        let copying = cfg!(any(target_arch = "wasm32", test)) && context.glow.is_some();
        let tiles = (blurring && (tiled || copying && glow::fits(regions, jobs, dirty.iter().copied()))).then(|| {
            context.glow_target.get_or_insert_with(|| glow::target(&context.device));
            glow::pack(&mut upload, jobs, regions, dirty, self.fade.hdr, place)
        });
        let mut copies = [[0; 6]; glow::MAX_JOBS];
        let copies = (tiles.is_some() && !tiled).then(|| glow::copies(&mut copies, regions, dirty));
        let canvas_at = upload.len() as u64;
        let jobs_at = canvas_at + std::mem::size_of_val(canvas) as u64;
        if blurring {
            upload.extend_from_slice(as_bytes(canvas));
        }
        if tiles.is_none() {
            for &i in dirty {
                upload.extend_from_slice(as_bytes(&jobs[regions[i].quads.clone()]));
            }
        }
        let regions_at = upload.len() as u64;
        let job_count = if blurring { ((regions_at - jobs_at) / QUAD_BYTES) as u32 } else { 0 };
        let regions_bytes = dirty_count as u64 * REGION_BYTES;
        if tiles.is_none() {
            for direction in [[1.0, 0.0], [0.0, 1.0]] {
                for &i in dirty {
                    let mut region = regions[i].region;
                    // The first pass samples only along rows. Its target is
                    // cleared, so the blank padding above and below the ink
                    // is already the correct input for the vertical pass.
                    if direction[0] == 1. {
                        let pad = (3. * region.params[0]).floor();
                        region.rect[1] += pad;
                        region.rect[3] -= 2. * pad;
                    }
                    region.params[1] = direction[0];
                    region.params[2] = direction[1];
                    upload.extend_from_slice(as_bytes(&[region]));
                }
            }
        }
        if blurring {
            context.blur_cache.remember(regions, jobs);
        }
        if blurring || !canvas.is_empty() {
            let data = if blurring { &upload[..] } else { as_bytes(canvas) };
            #[cfg(all(target_arch = "wasm32", not(feature = "webgl")))]
            if context.submit_batch(
                &frame,
                commands::Draw {
                    canvas,
                    upload: data,
                    tiles,
                    plain,
                    copies,
                    sources: job_count,
                    dirty: if blurring { dirty_count } else { 0 },
                    partial,
                },
            ) {
                context.present_surfaces(frame);
                self.remember_frame(upload, scene, atlas_size, kept);
                return;
            }
            context.instances.write(&context.device, &context.queue, data);
        }
        context.bind();
        if tiles.is_some() {
            context.bind_glow();
        }
        if let Some(timer) = context.timer.as_mut() {
            timer.begin();
        }

        let mut encoder = context.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        context.record_masks(&mut encoder);
        if blurring {
            context.prepare_mips(&mut encoder);
        }
        // The atlas pipeline already targets RGBA16F with the same shader,
        // blend state and layout. Bind the canvas globals for the final pass.
        #[cfg(target_arch = "wasm32")]
        let hdr = context.config.color_space == wgpu::SurfaceColorSpace::ExtendedSrgb;
        #[cfg(target_arch = "wasm32")]
        let view = frame.base.as_ref().map(|tex| tex.texture.create_view(&Default::default()));
        #[cfg(not(target_arch = "wasm32"))]
        let (view, hdr) = (Some(context.output.as_ref().unwrap().create_view(&Default::default())), context.config.hdr);
        {
            let Context {
                atlas,
                bindings,
                quad_to_atlas,
                quad_to_canvas,
                text_to_canvas,
                blur,
                clear_blur,
                instances,
                timer,
                pages,
                ..
            } = &*context;
            // Keep the canvas in one ordered draw. Most frames only need the
            // red mask and the finished blur atlas, even as exact weights change.
            let canvas_pipeline = if hdr {
                quad_to_atlas
            } else if canvas.iter().all(|q| q.text_or_blur() && q.wave[1] == 0.) {
                text_to_canvas
            } else {
                quad_to_canvas
            };
            let writes = |pass| timer.as_ref().and_then(|t| t.writes(pass));
            let transparent = Some(wgpu::Color::TRANSPARENT);
            if let Some(count) = tiles {
                let timestamp_writes = writes(false).map(|w| wgpu::ComputePassTimestampWrites {
                    query_set: w.query_set,
                    beginning_of_pass_write_index: w.beginning_of_pass_write_index,
                    end_of_pass_write_index: w.end_of_pass_write_index,
                });
                let mut pass =
                    encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: None, timestamp_writes });
                pass.set_pipeline(context.glow.as_ref().unwrap());
                pass.set_bind_group(0, &bindings.glow.as_ref().unwrap().1, &[]);
                pass.dispatch_workgroups(count, 1, 1);
                drop(pass);
                if let (Some(copies), Some(from), Some(to)) = (copies, &context.glow_target, atlas) {
                    for &[from_x, from_y, x, y, width, height] in copies {
                        encoder.copy_texture_to_texture(
                            glow::corner(&from.texture, from_x, from_y),
                            glow::corner(&to.textures[0], x, y),
                            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                        );
                    }
                }
            } else if let (true, Some(atlas), Some(jobs_bind), Some(blur_binds)) =
                (blurring, atlas.as_ref(), bindings.jobs.as_ref(), bindings.blur.as_ref())
            {
                let clear = if partial { None } else { transparent };
                let mut pass = render_pass(&mut encoder, &atlas.views[0], clear, writes(false));
                if partial {
                    pass.set_pipeline(clear_blur);
                    pass.set_bind_group(0, &blur_binds[1], &[]);
                    // Clear the whole region. Only the horizontal pass skips its blank rows.
                    pass.set_vertex_buffer(
                        0,
                        instances.buffer.slice(regions_at + regions_bytes..regions_at + 2 * regions_bytes),
                    );
                    pass.draw(0..4, 0..dirty_count);
                }
                pass.set_pipeline(quad_to_atlas);
                pass.set_bind_group(0, jobs_bind, &[]);
                pass.set_vertex_buffer(0, instances.buffer.slice(jobs_at..regions_at));
                pass.draw(0..4, 0..job_count);
                drop(pass);
                // Across from the first texture into the second, then down back into the first,
                // where the canvas reads it. Only the final texture holds cached regions.
                for (index, (from, to)) in [(0usize, 1usize), (1, 0)].into_iter().enumerate() {
                    let mut pass =
                        render_pass(&mut encoder, &atlas.views[to], if to == 0 { clear } else { transparent }, None);
                    pass.set_pipeline(blur);
                    pass.set_bind_group(0, &blur_binds[from], &[]);
                    let start = regions_at + regions_bytes * index as u64;
                    pass.set_vertex_buffer(0, instances.buffer.slice(start..start + regions_bytes));
                    pass.draw(0..4, 0..dirty_count);
                }
            }
            #[cfg(target_arch = "wasm32")]
            let final_strip = frame.strips.iter().rposition(Option::is_some);
            #[cfg(target_arch = "wasm32")]
            let last = final_strip.is_none();
            #[cfg(not(target_arch = "wasm32"))]
            let last = true;
            if let Some(view) = &view {
                let mut pass = render_pass(&mut encoder, view, transparent, writes(last));
                if let (true, Some(bind)) = (!canvas.is_empty() && pages.is_some(), bindings.canvas.as_ref()) {
                    pass.set_pipeline(canvas_pipeline);
                    pass.set_bind_group(0, bind, &[]);
                    pass.set_vertex_buffer(0, instances.buffer.slice(canvas_at..jobs_at));
                    pass.draw(0..4, 0..canvas.len() as u32);
                }
            }
            #[cfg(target_arch = "wasm32")]
            for (index, texture) in frame.strips.iter().enumerate() {
                let Some(texture) = texture else { continue };
                let view = texture.texture.create_view(&Default::default());
                let mut pass = render_pass(&mut encoder, &view, transparent, writes(final_strip == Some(index)));
                if !canvas.is_empty() {
                    pass.set_pipeline(canvas_pipeline);
                    pass.set_bind_group(0, &bindings.strips[index], &[]);
                    pass.set_vertex_buffer(0, instances.buffer.slice(canvas_at..jobs_at));
                    pass.draw(0..4, 0..canvas.len() as u32);
                }
            }
        }
        let timed = context.timer.as_mut().and_then(|t| t.end(&mut encoder));
        context.queue.submit([encoder.finish()]);
        #[cfg(target_arch = "wasm32")]
        context.present_surfaces(frame);
        if let (Some(timer), Some(timed)) = (context.timer.as_ref(), timed) {
            timer.read(timed);
        }
        self.remember_frame(
            upload,
            scene,
            atlas_size,
            #[cfg(target_arch = "wasm32")]
            kept,
        );
    }

    fn remember_frame(
        &mut self,
        upload: Vec<u8>,
        scene: &[Quad],
        atlas_size: Option<(u32, u32)>,
        #[cfg(target_arch = "wasm32")] kept: rows::Ends,
    ) {
        self.changed = false;
        self.drawn += 1;
        let context = self.context.as_mut().unwrap();
        context.palette_dirty = false;
        context.upload = upload;
        context.shown_atlas = atlas_size;
        #[cfg(target_arch = "wasm32")]
        if kept != rows::Ends::default() && scene.len() == context.shown.len() {
            kept.middle_mut(&mut context.shown).copy_from_slice(kept.middle(scene));
            return;
        }
        context.shown.clear();
        context.shown.extend_from_slice(scene);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct OutputSize {
    hdr: bool,
    width: u32,
    height: u32,
}

#[cfg(not(target_arch = "wasm32"))]
impl Gpu {
    pub async fn offscreen() -> Result<Self, String> {
        // Keep device and queue ownership local, but enter the native driver loader only once.
        static INSTANCE: std::sync::OnceLock<wgpu::Instance> = std::sync::OnceLock::new();
        let instance = INSTANCE
            .get_or_init(|| wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle()))
            .clone();
        let adapter =
            instance.request_adapter(&wgpu::RequestAdapterOptions::default()).await.map_err(|e| e.to_string())?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("braccato"),
                required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
                ..Default::default()
            })
            .await
            .map_err(|e| e.to_string())?;
        let mut gpu = Self::new()?;
        gpu.context = Some(Context::new(Connected { instance, adapter, device, queue })?);
        Ok(gpu)
    }
    pub fn set_hdr(&mut self, requested: bool) -> Result<(), String> {
        let c = self.context.as_mut().ok_or("No GPU device")?;
        if requested && c.atlas_format != wgpu::TextureFormat::Rgba16Float {
            return Err("Adapter lacks filterable, blendable RGBA16Float".into());
        }
        if c.config.hdr != requested {
            c.config.hdr = requested;
            c.output = None;
            c.configured = false;
            self.set_color_range(requested);
        }
        Ok(())
    }
    pub fn device_queue(&self) -> Option<(&wgpu::Device, &wgpu::Queue)> {
        let context = self.context.as_ref()?;
        Some((&context.device, &context.queue))
    }
    pub fn output(&self) -> Option<&wgpu::Texture> {
        self.context.as_ref()?.output.as_ref()
    }
    pub fn readback(&self) -> Result<Vec<u8>, String> {
        let c = self.context.as_ref().ok_or("no device")?;
        let texture = self.output().ok_or("no frame")?;
        let size = texture.size();
        let row = size.width * if c.config.hdr { 8 } else { 4 };
        let stride = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = c.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame export"),
            size: u64::from(stride) * u64::from(size.height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = c.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride), rows_per_image: None },
            },
            size,
        );
        c.queue.submit([encoder.finish()]);
        let (send, recv) = std::sync::mpsc::channel();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |result| {
            let _ = send.send(result);
        });
        c.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| e.to_string())?;
        recv.recv().map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
        let data = buffer.slice(..).get_mapped_range().map_err(|e| e.to_string())?;
        let mut result = Vec::with_capacity((row * size.height) as usize);
        for bytes in data.chunks_exact(stride as usize) {
            result.extend_from_slice(&bytes[..row as usize]);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_canvas_interop_failures_switch_gpu_preference() {
        assert!(canvas_import_failed(
            "Requested allocation size (3194880) is smaller than the image requires (3383296)."
        ));
        assert!(canvas_import_failed("vkAllocateMemory failed with <Unknown VkResult: -1000072003>"));
        assert!(canvas_import_failed("vkAllocateMemory failed with VK_ERROR_INVALID_EXTERNAL_HANDLE"));
        assert!(!canvas_import_failed("vkAllocateMemory failed with VK_ERROR_OUT_OF_DEVICE_MEMORY"));
        assert!(!canvas_import_failed("Invalid TextureView"));
    }

    #[test]
    fn padded_upload_clears_both_margins_even_with_overlapping_row_copies() {
        let mut pixels = (1..=36).collect::<Vec<u8>>();
        pad_rows(&mut pixels, (3, 3), (4, 4), 4);
        for (i, row) in pixels.chunks(16).enumerate() {
            if i == 3 {
                assert_eq!(row, [0; 16]);
            } else {
                assert_eq!(&row[..12], &(1..=36).skip(i * 12).take(12).collect::<Vec<_>>());
                assert_eq!(&row[12..], &[0; 4]);
            }
        }
    }

    #[test]
    fn coverage_upload_keeps_red_and_clears_padding() {
        let mut pixels = (1..=24).collect::<Vec<u8>>();
        pad_rows(&mut pixels, (3, 2), (4, 3), 1);
        assert_eq!(pixels, [1, 5, 9, 0, 13, 17, 21, 0, 0, 0, 0, 0]);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[ignore = "requires a native wgpu adapter"]
    fn direct_mask_filter_matches_interpolated_mips() {
        let mut gpu = pollster::block_on(Gpu::offscreen()).unwrap();
        gpu.resize(56., 40., 1.);
        // Irregular coverage and a fractional origin exercise both the box
        // averages and interpolation between adjacent mip texels.
        let pixels = (0..80 * 56).flat_map(|i| [(i * 79 + i / 80 * 43) as u8, 0, 0, 255]).collect();
        let mask = gpu.upload_line(Pixels::Rgba(pixels, 80, 56)).unwrap();
        let regions = [BlurInput {
            upload: mask.upload,
            quads: 0..1,
            region: BlurRegion { rect: [0., 0., 56., 40.], params: [1.75, 0., 0., 0.] },
        }];
        let canvas = [Quad {
            rect: [0., 0., 56., 40.],
            uv: [1., 1., 55., 39.],
            wave: [0., 0., Quad::BLURRED, 0.],
            ..Quad::default()
        }];
        for (level, width) in [(1, 2.), (2, 4.)] {
            let mut jobs = [Quad {
                rect: [7.25, 5.625, 78.5 / width, 54.5 / width],
                uv: [0.75, 0.75, 79.25, 55.25],
                lit: [1.; 4],
                ramp: [0., 0., 1., 0.],
                wave: [0., 0., Quad::TEXT, -width],
                ..Quad::default()
            }];
            mask.place(&mut jobs);
            gpu.draw(&canvas, &jobs, &regions, (56, 40), false);
            let direct = gpu.readback().unwrap();
            assert!(direct.iter().any(|&v| v > 64));

            gpu.require_mip(mask.upload, level);
            jobs[0].wave[3] = level as f32;
            gpu.draw(&canvas, &jobs, &regions, (56, 40), false);
            let reference = gpu.readback().unwrap();
            let delta = reference.iter().zip(&direct).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(delta <= 2, "mip level {level} differed by {delta}");
        }
    }

    #[test]
    fn mip_updates_cover_partial_blocks_and_levels_skipped_since_the_last_change() {
        let mut line = LineMips {
            upload: 0,
            layer: 1,
            at: (32, 48),
            held: (144, 80),
            ready: 3,
            wanted: 3,
            patch_through: 0,
            patch: [0; 4],
        };
        line.update(1, (7, 9), (10, 11));
        assert_eq!(line.scissor(1), [19, 28, 6, 6]);
        assert_eq!(line.scissor(3), [4, 7, 3, 2]);
        // A second patch before drawing includes both dirty rectangles.
        line.update(2, (65, 3), (7, 14));
        assert_eq!(line.scissor(1), [19, 25, 33, 9]);
        assert_eq!(line.scissor(3), [4, 6, 9, 3]);
        // Only level 1 was generated before another, unrelated word changed.
        line.ready = 1;
        line.update(3, (64, 8), (8, 8));
        assert_eq!(line.scissor(1), [48, 28, 4, 4]);
        assert_eq!(line.scissor(2), [8, 12, 36, 20]);
    }

    #[test]
    fn blur_cache_tolerates_only_small_changes_from_the_last_rendered_atlas() {
        let mut cache = BlurCache::default();
        let region = BlurRegion { rect: [0., 0., 20., 30.], params: [1.5, 0., 0., 0.] };
        let mut inputs = [
            BlurInput { upload: 1, quads: 0..1, region },
            BlurInput { upload: 2, quads: 1..2, region: BlurRegion { rect: [20., 0., 20., 30.], ..region } },
        ];
        let mut quads = [Quad {
            rect: [6., 6., 8., 18.],
            wave: [0., 0., 5., 0.],
            lit: [0.2; 4],
            unlit: [0.2; 4],
            ..Default::default()
        }; 2];
        cache.compare(&inputs, &quads, true);
        cache.remember(&inputs, &quads);

        // Two small changes must add up against the original image even
        // if a neighbouring region is redrawn in between.
        inputs[0].region.params[0] += 0.005;
        quads[0].rect[1] += 0.02;
        quads[0].lit = [0.2003; 4];
        quads[0].unlit = quads[0].lit;
        cache.compare(&inputs, &quads, false);
        assert!(cache.dirty.is_empty());
        quads[0].rect[1] += 0.02;
        cache.compare(&inputs, &quads, false);
        assert_eq!(cache.dirty, [0]);
        quads[0].rect[1] -= 0.02;
        inputs[1].upload += 1;
        cache.compare(&inputs, &quads, false);
        assert_eq!(cache.dirty, [1]);
        cache.remember(&inputs, &quads);
        cache.compare(&inputs, &quads, false);
        assert!(cache.dirty.is_empty());
        quads[0].rect[1] += 0.02;
        cache.compare(&inputs, &quads, false);
        assert_eq!(cache.dirty, [0]);

        // HDR colours and kernel tap count changes require an exact match.
        inputs[0].region.params[0] = 2.;
        quads[1].lit[0] = 1.2;
        quads[1].unlit = quads[1].lit;
        cache.compare(&inputs, &quads, true);
        cache.remember(&inputs, &quads);
        inputs[0].region.params[0] += 0.001;
        quads[1].rect[1] += 0.001;
        assert!(!cache.near(0, &inputs[0], &quads));
        assert!(!cache.near(1, &inputs[1], &quads));
    }

    #[test]
    fn blur_cache_needs_matching_upload_geometry_kernel_and_atlas() {
        let mut cache = BlurCache::default();
        let mut inputs: Vec<_> = (0..4)
            .map(|i| BlurInput {
                upload: i as u64,
                quads: i..i + 1,
                region: BlurRegion { rect: [(i * 10) as f32, 0., 10., 12.], params: [2., 0., 0., 0.] },
            })
            .collect();
        let mut quads = [Quad::default(); 4];
        cache.compare(&inputs, &quads, true);
        cache.remember(&inputs, &quads);
        cache.compare(&inputs, &quads, false);
        assert!(cache.dirty.is_empty());
        inputs[0].upload += 1;
        inputs[1].region.params[0] = 3.;
        quads[2].lit[0] = 0.5;
        cache.compare(&inputs, &quads, false);
        assert_eq!(cache.dirty, [0, 1, 2]);
        cache.compare(&inputs, &quads, true);
        assert_eq!(cache.dirty, [0, 1, 2, 3]);
    }
}
