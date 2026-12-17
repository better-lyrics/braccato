//! Rasterizes a line once, or when direct weights change. Text and icons share a staging canvas.
//!
//! Browser layout uses the page's text engine for shaping, fallback fonts and hinting.
//! Text is drawn as coverage in the red channel, which the shader tints. Glyphs with colours of
//! their own (emoji) are drawn as they are. Nothing is blurred here: glows and blurred lines are
//! blurred on the GPU from the same texture (see `gpu.rs`), at whatever radius they have that frame.

use crate::dom;
use crate::gpu::{Gpu, LineTexture};
use crate::layout::{Ink, LineLayout, Placement, Rect, Slot, TextRun};
use crate::theme::TextShadow;
use crate::weights::Stages;
use std::ops::Range;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, Path2d};

/// The note's outline in its 24-unit view box (Material Symbols "music_note").
const NOTE_PATH: &str = "M10 21q-1.65 0-2.825-1.175T6 17t1.175-2.825T10 13q.575 0 1.063.138t.937.412V4q0-.425.288-.712T13 3h4q.425 0 .713.288T18 4v2q0 .425-.288.713T17 7h-3v10q0 1.65-1.175 2.825T10 21";

const MAX_TEXTURE_WIDTH: f32 = 4096.0;
/// How far left of a shadow its text is drawn, in CSS pixels: past any slot's clip.
const SHADOW_AWAY_PX: f32 = 100_000.0;
const GAP: f32 = 2.0;

pub struct Rasterizer {
    canvas: HtmlCanvasElement,
    context: CanvasRenderingContext2d,
    note: Option<Path2d>,
    /// Whether the context has `filter` (not before Safari 18).
    has_filter: bool,
    /// Images the view has loaded, by address, for image highlights.
    pub images: std::collections::HashMap<String, web_sys::HtmlImageElement>,
}

impl Rasterizer {
    /// Draws with a canvas of `doc`, whose fonts it resolves text against.
    pub fn new(doc: &web_sys::Document) -> Rasterizer {
        let canvas: HtmlCanvasElement = doc.create_element("canvas").unwrap().unchecked_into();
        // Kept in memory rather than on the GPU: uploading a GPU canvas into the line pages takes
        // Chrome's slow path, 8 to 15 ms a line, where this one takes well under 1 ms.
        let options = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&options, &JsValue::from_str("willReadFrequently"), &JsValue::TRUE);
        let context: CanvasRenderingContext2d =
            canvas.get_context_with_context_options("2d", &options).unwrap().unwrap().unchecked_into();
        let has_filter = js_sys::Reflect::has(context.as_ref(), &JsValue::from_str("filter")).unwrap_or(false);
        Rasterizer {
            canvas,
            context,
            note: Path2d::new_with_path_string(NOTE_PATH).ok(),
            has_filter,
            images: Default::default(),
        }
    }

    /// Pack each slot on the canvas for upload to the line pages.
    pub fn draw_line(&mut self, layout: &mut LineLayout, dpr: f32, gpu: &mut Gpu) -> Option<LineTexture> {
        if layout.slots.is_empty() {
            return None;
        }
        let (width, height) = pack(layout, dpr, gpu.packing_width());
        let (w, h) = (width as u32, height as u32);
        self.draw_slots(layout, dpr, (w, h), 0..layout.slots.len());
        gpu.upload_line(w, h, |width, height| {
            // getImageData supplies transparent black beyond the edge,
            // including the margin needed to isolate coarse mip levels.
            self.read(layout, 0..layout.slots.len(), dpr, (0, 0), (width, height))
        })
    }

    /// Exact weights can change a single syllable every frame. Repaint
    /// just the affected slots on their shelf. A change spanning shelves
    /// falls back to the whole line so it never erases a neighbouring slot.
    pub(crate) fn update_line(
        &self,
        layout: &mut LineLayout,
        dpr: f32,
        mut slots: Range<usize>,
        texture: &mut LineTexture,
        gpu: &mut Gpu,
    ) -> bool {
        let size = (texture.width, texture.height);
        let changed = &layout.slots[slots.clone()];
        let (x, y) = changed[0].placement.tex;
        let (at, (w, h)) = if changed.iter().all(|s| s.weighted() && s.placement.tex.1 == y) {
            let (mut width, mut height) = (0.0f32, 0.0f32);
            for slot in changed {
                let (_, _, w, h) = mask_bounds(slot.rect, slot.margin, dpr);
                width = width.max(slot.placement.tex.0 + w - x);
                height = height.max(h);
            }
            ((x as u32, y as u32), (width as u32, height as u32))
        } else {
            slots = 0..layout.slots.len();
            ((0, 0), size)
        };
        self.draw_slots(layout, dpr, size, slots.clone());
        self.read(layout, slots, dpr, at, (w, h)).is_some_and(|pixels| gpu.update_line(texture, at, (w, h), &pixels))
    }

    /// Reading the CPU canvas also avoids copyExternalImageToTexture
    /// throwing after a WebGPU canvas has presented on SwiftShader.
    fn read(
        &self,
        layout: &mut LineLayout,
        slots: Range<usize>,
        dpr: f32,
        at: (u32, u32),
        (w, h): (u32, u32),
    ) -> Option<Vec<u8>> {
        let image = self.context.get_image_data(at.0 as f64, at.1 as f64, w as f64, h as f64).ok()?;
        let mut pixels = image.data().0;
        premultiply(&mut pixels);
        trim_masks(&mut layout.slots[slots], layout.stages, dpr, &pixels, w as usize, at);
        Some(pixels)
    }

    fn draw_slots(&self, layout: &LineLayout, dpr: f32, (w, h): (u32, u32), slots: Range<usize>) {
        let ctx = &self.context;
        if self.canvas.width() == w && self.canvas.height() == h {
            // Direct weight animation often redraws the same line many times.
            ctx.clear_rect(0., 0., w as f64, h as f64);
        } else {
            self.canvas.set_width(w);
            self.canvas.set_height(h);
        }
        ctx.set_global_composite_operation("lighter").ok();
        ctx.set_text_align("left");
        ctx.set_text_baseline("alphabetic");

        let skip = layout.slots[..slots.start]
            .iter()
            .map(|s| match &s.ink {
                Ink::WeightedText(runs) => runs.len(),
                _ => 0,
            })
            .sum();
        let mut direct = layout.exact_weights.iter().skip(skip);
        for slot in &layout.slots[slots] {
            if matches!(slot.ink, Ink::Ring | Ink::Pill { .. }) {
                continue;
            }
            let Placement { tex, origin, weight_stride, .. } = slot.placement;
            let strips = if slot.weighted() { layout.stages.strips() } else { 1 };
            for strip in 0..strips {
                let tex = (tex.0, tex.1 + strip as f32 * weight_stride);
                let region = Rect {
                    x: tex.0,
                    y: tex.1,
                    w: ((slot.rect.right() + slot.margin) * dpr).ceil() - origin.0,
                    h: ((slot.rect.bottom() + slot.margin) * dpr).ceil() - origin.1,
                };
                ctx.save();
                ctx.begin_path();
                ctx.rect(region.x as f64, region.y as f64, region.w as f64, region.h as f64);
                ctx.clip();
                if slot.weighted() {
                    // The three masks add into independent channels. Opaque black
                    // prevents unpremultiplication from changing their coverage.
                    ctx.set_fill_style_str("#000");
                    ctx.fill_rect(region.x as f64, region.y as f64, region.w as f64, region.h as f64);
                }
                // Line coordinates to texture pixels.
                let (dx, dy) = ((tex.0 - origin.0) as f64, (tex.1 - origin.1) as f64);
                ctx.set_transform(dpr as f64, 0.0, 0.0, dpr as f64, dx, dy).ok();
                match &slot.ink {
                    Ink::Text(runs) if slot.color => {
                        // Emoji keep their colours: drawn plainly, white where the font leaves it to us.
                        ctx.set_global_composite_operation("source-over").ok();
                        self.text_layer(runs, "#ffffff", None);
                        ctx.set_global_composite_operation("lighter").ok();
                    }
                    Ink::Text(runs) => self.text_layer(runs, "#ff0000", None),
                    Ink::WeightedText(runs) => {
                        let crate::layout::Owner::Part(index) = slot.owner else { unreachable!() };
                        let base = layout.parts[index].weight;
                        if layout.stages == Stages::Exact {
                            for run in runs {
                                let weight = direct.next().copied().filter(|&w| w != base);
                                self.text_layer(std::slice::from_ref(run), "#ff0000", weight);
                            }
                        } else {
                            let triple = layout.stages.triple(base.clamp(100., 900.), strip);
                            for (channel, weight) in ["#ff0000", "#00ff00", "#0000ff"].into_iter().zip(triple) {
                                self.text_layer(runs, channel, (weight != base).then_some(weight));
                            }
                        }
                    }
                    Ink::Note => self.note(slot.rect),
                    Ink::NoteText(text, font) => self.note_text(slot.rect, text, font),
                    Ink::Dots => self.dots(slot.rect),
                    Ink::NoteImage(url) => {
                        ctx.set_global_composite_operation("source-over").ok();
                        self.note_image(slot.rect, dpr, url);
                        ctx.set_global_composite_operation("lighter").ok();
                    }
                    Ink::Ring | Ink::Pill { .. } => unreachable!(),
                    Ink::Shadow(runs, shadows, _) => {
                        ctx.set_global_composite_operation("source-over").ok();
                        self.shadows(runs, shadows, dpr);
                        ctx.set_global_composite_operation("lighter").ok();
                    }
                }
                ctx.restore();
            }
        }
    }

    /// Draws `runs` as coverage in `channel`.
    fn text_layer(&self, runs: &[TextRun], channel: &str, weight: Option<f32>) {
        let ctx = &self.context;
        ctx.set_fill_style_str(channel);
        for run in runs {
            ctx.set_font(&run.font);
            set_optional(ctx, "direction", if run.rtl { "rtl" } else { "ltr" });
            set_optional(ctx, "letterSpacing", &run.letter_spacing);
            set_optional(ctx, "lang", if run.lang.is_empty() { "inherit" } else { &run.lang });
            if let Some(clip) = run.clip {
                ctx.save();
                ctx.begin_path();
                ctx.rect(clip.x as f64, clip.y as f64 - clip.h as f64, clip.w as f64, clip.h as f64 * 3.0);
                ctx.clip();
            }
            if let Some(weight) = weight {
                // Draw at the original advance, so changing weight never moves a
                // neighbour, breaks cursive joining or alters the highlight boundary.
                ctx.save();
                let width = || ctx.measure_text(&run.text).map_or(0., |m| m.width());
                let original = width();
                // computed_font emits "<style> <weight> <size> <family>".
                if let Some((prefix, rest)) = run.font.split_once(' ') {
                    if let Some((_, suffix)) = rest.split_once(' ') {
                        ctx.set_font(&format!("{prefix} {weight} {suffix}"));
                    }
                }
                let advance = width();
                ctx.translate(run.x as f64, run.baseline as f64).ok();
                if original > 0. && advance > 0. {
                    ctx.scale(original / advance, 1.).ok();
                }
                ctx.fill_text(&run.text, 0., 0.).ok();
                ctx.restore();
            } else {
                ctx.fill_text(&run.text, run.x as f64, run.baseline as f64).ok();
            }
            if run.clip.is_some() {
                ctx.restore();
            }
        }
    }

    /// The runs' shadows in their own colours, without the runs: the text is drawn far to the left,
    /// outside the slot's clip, and its shadow offset back to where the text is. The last shadow is
    /// drawn first, so the first is on top, as in CSS. Shadow lengths are in texture pixels: the
    /// context's transform does not scale them.
    fn shadows(&self, runs: &[TextRun], shadows: &[TextShadow], dpr: f32) {
        let ctx = &self.context;
        let away = SHADOW_AWAY_PX as f64;
        ctx.set_fill_style_str("#000");
        for shadow in shadows.iter().rev() {
            ctx.set_shadow_color("transparent");
            ctx.set_shadow_color(&shadow.color);
            ctx.set_shadow_offset_x(shadow.x as f64 * dpr as f64 + away * dpr as f64);
            ctx.set_shadow_offset_y(shadow.y as f64 * dpr as f64);
            ctx.set_shadow_blur(shadow.blur as f64 * dpr as f64);
            for run in runs {
                ctx.set_font(&run.font);
                set_optional(ctx, "direction", if run.rtl { "rtl" } else { "ltr" });
                set_optional(ctx, "letterSpacing", &run.letter_spacing);
                set_optional(ctx, "lang", if run.lang.is_empty() { "inherit" } else { &run.lang });
                if let Some(clip) = run.clip {
                    // A joined run is cut to its word; the shadow of that cut spreads past it.
                    let reach = shadow.reach();
                    ctx.save();
                    ctx.begin_path();
                    ctx.rect(
                        (clip.x - reach) as f64,
                        (clip.y - clip.h - reach) as f64,
                        (clip.w + 2.0 * reach) as f64,
                        (clip.h * 3.0 + 2.0 * reach) as f64,
                    );
                    ctx.clip();
                }
                let _ = ctx.fill_text(&run.text, run.x as f64 - away, run.baseline as f64);
                if run.clip.is_some() {
                    ctx.restore();
                }
            }
        }
        ctx.set_shadow_color("transparent");
        ctx.set_shadow_blur(0.0);
        ctx.set_shadow_offset_x(0.0);
        ctx.set_shadow_offset_y(0.0);
    }

    /// The theme's text in the note's square, as coverage, centred on it.
    fn note_text(&self, square: Rect, text: &str, font: &str) {
        let ctx = &self.context;
        ctx.set_font(font);
        set_optional(ctx, "letterSpacing", "0px");
        ctx.set_text_align("center");
        ctx.set_text_baseline("middle");
        ctx.set_fill_style_str("#ff0000");
        let _ = ctx.fill_text(text, (square.x + square.w / 2.0) as f64, (square.y + square.h / 2.0) as f64);
        ctx.set_text_align("left");
        ctx.set_text_baseline("alphabetic");
    }

    /// Three dots across `rect`, each as tall as it, as coverage.
    fn dots(&self, rect: Rect) {
        let ctx = &self.context;
        let d = rect.h;
        let gap = (rect.w - 3.0 * d) / 2.0;
        ctx.set_fill_style_str("#ff0000");
        for i in 0..3 {
            ctx.begin_path();
            let cx = rect.x + d / 2.0 + i as f32 * (d + gap);
            let _ = ctx.arc((cx) as f64, (rect.y + d / 2.0) as f64, (d / 2.0) as f64, 0.0, std::f64::consts::TAU);
            ctx.fill();
        }
    }

    fn note(&self, square: Rect) {
        let Some(path) = &self.note else { return };
        let ctx = &self.context;
        let unit = square.h / 24.0;
        ctx.save();
        ctx.translate(square.x as f64, square.y as f64).ok();
        ctx.scale(unit as f64, unit as f64).ok();
        ctx.set_fill_style_str("#ff0000");
        ctx.fill_with_path_2d(path);
        ctx.restore();
    }

    /// The note's image fill: the image stretched over the note's 24-unit view box and cut to its
    /// silhouette, over a one-unit blur of itself, which is the glow the DOM renderer gave it (the
    /// image's own colours blurred, not a tint). The shader cuts both to the rising fill.
    fn note_image(&self, square: Rect, dpr: f32, url: &str) {
        let (Some(path), Some(image)) = (&self.note, self.images.get(url)) else { return };
        // Cut to the silhouette on a canvas of its own first, so the blur spreads past the cut.
        let side = (square.h * dpr).ceil().max(1.0);
        let doc = dom::doc_of(&self.canvas);
        let scratch: HtmlCanvasElement = doc.create_element("canvas").unwrap().unchecked_into();
        scratch.set_width(side as u32);
        scratch.set_height(side as u32);
        let Some(sctx) = scratch.get_context("2d").ok().flatten() else { return };
        let sctx: CanvasRenderingContext2d = sctx.unchecked_into();
        sctx.scale((side / 24.0) as f64, (side / 24.0) as f64).ok();
        sctx.clip_with_path_2d(path);
        let _ = sctx.draw_image_with_html_image_element_and_dw_and_dh(image, 0.0, 0.0, 24.0, 24.0);

        let ctx = &self.context;
        let (x, y, w, h) = (square.x as f64, square.y as f64, square.w as f64, square.h as f64);
        if self.has_filter {
            // Filter lengths are in texture pixels; the glow is one view-box unit.
            ctx.set_filter(&format!("blur({}px)", square.h / 24.0 * dpr));
            let _ = ctx.draw_image_with_html_canvas_element_and_dw_and_dh(&scratch, x, y, w, h);
            ctx.set_filter("none");
        }
        let _ = ctx.draw_image_with_html_canvas_element_and_dw_and_dh(&scratch, x, y, w, h);
    }
}

/// Context properties not every engine has (`letterSpacing`, `lang`): set when present.
fn set_optional(ctx: &CanvasRenderingContext2d, key: &str, value: &str) {
    let target: &JsValue = ctx.as_ref();
    if js_sys::Reflect::has(target, &JsValue::from_str(key)).unwrap_or(false) {
        dom::set(target, key, &JsValue::from_str(value));
    }
}

/// Shelf-packs the slots of a line, rows left to right. Each slot's origin is a whole device pixel
/// in line space so that, drawn at rest, every texel lands on one device pixel.
fn pack(layout: &mut LineLayout, dpr: f32, page_width: u32) -> (f32, f32) {
    let mut sizes: Vec<(f32, f32, f32, f32)> = Vec::with_capacity(layout.slots.len());
    for slot in &mut layout.slots {
        // Rounded backgrounds and rings are drawn by the GPU without a texture.
        if matches!(slot.ink, Ink::Ring | Ink::Pill { .. }) {
            sizes.push((0., 0., 0., 0.));
            continue;
        }
        let rect = slot.rect;
        let (ox, oy, w, h) = mask_bounds(rect, slot.margin, dpr);
        let strips = if slot.weighted() { layout.stages.strips() } else { 1 };
        slot.placement.weight_stride = if strips > 1 { h + GAP } else { 0. };
        sizes.push((ox, oy, w, h + slot.placement.weight_stride * (strips - 1) as f32));
    }
    let widest = sizes.iter().map(|s| s.2).fold(0.0, f32::max);
    // The final slot also leaves GAP texels. A single wide slot must stay intact.
    let shelf_width = MAX_TEXTURE_WIDTH.min(page_width as f32 - GAP).max(widest);
    let (mut x, mut y, mut shelf_height, mut used_width) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for (slot, (ox, oy, w, h)) in layout.slots.iter_mut().zip(sizes) {
        if x > 0.0 && x + w > shelf_width {
            x = 0.0;
            y += shelf_height + GAP;
            shelf_height = 0.0;
        }
        slot.placement.tex = (x, y);
        slot.placement.origin = (ox, oy);
        x += w + GAP;
        used_width = used_width.max(x);
        shelf_height = shelf_height.max(h);
    }
    (used_width.max(1.0), (y + shelf_height).max(1.0))
}

fn mask_bounds(rect: Rect, margin: f32, dpr: f32) -> (f32, f32, f32, f32) {
    let ox = ((rect.x - margin) * dpr).floor();
    let oy = ((rect.y - margin) * dpr).floor();
    let w = ((rect.right() + margin) * dpr).ceil() - ox;
    let h = ((rect.bottom() + margin) * dpr).ceil() - oy;
    (ox, oy, w, h)
}

/// The overhang reserved for an arbitrary font is often taller than the ink.
/// Inspect the existing upload once, including all RGB weights and strips,
/// so an animated letter never clips an accent or changes its pivot.
fn trim_masks(slots: &mut [Slot], stages: Stages, dpr: f32, pixels: &[u8], stride: usize, at: (u32, u32)) {
    let rows = pixels.as_chunks::<4>().0;
    for slot in slots {
        if slot.color || !matches!(slot.ink, Ink::Text(_) | Ink::WeightedText(_)) {
            continue;
        }
        let strips = if slot.weighted() { stages.strips() } else { 1 };
        let (_, origin, w, h) = mask_bounds(slot.rect, slot.margin, dpr);
        let p = &mut slot.placement;
        let (x, y) = ((p.tex.0 as u32 - at.0) as usize, (p.tex.1 as u32 - at.1) as usize);
        let mut top = h as usize;
        let mut bottom = 0;
        for strip in 0..strips {
            let start = (y + strip * p.weight_stride as usize) * stride + x;
            let ink = |row: usize| {
                let i = start + row * stride;
                rows[i..i + w as usize].iter().any(|px| u32::from_le_bytes(*px) & 0xffffff != 0)
            };
            if let Some(first) = (0..top).find(|&row| ink(row)) {
                top = first;
            }
            if let Some(last) = (bottom..h as usize).rev().find(|&row| ink(row)) {
                bottom = last + 1;
            }
        }
        p.ink_rows = (top < bottom).then(|| ((origin + top as f32 - 1.) / dpr, (origin + bottom as f32 + 1.) / dpr));
    }
}

/// Multiplies each RGBA pixel's colour by its alpha, as `getImageData` hands them back undone.
fn premultiply(pixels: &mut [u8]) {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let alpha = pixel[3] as u32;
        if alpha == 0 {
            *pixel = [0; 4];
        } else if alpha < 255 {
            for channel in &mut pixel[..3] {
                *channel = ((*channel as u32 * alpha + 127) / 255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trimming_a_partial_upload_keeps_all_sampled_weights_and_their_filter_margin() {
        let mut slot = Slot {
            ink: Ink::WeightedText(vec![]),
            owner: crate::layout::Owner::Part(0),
            rect: Rect { x: 1., y: 10., w: 2., h: 8. },
            margin: 0.,
            halo: false,
            color: false,
            glyphs: vec![],
            placement: Placement { tex: (40., 12.), weight_stride: 10., ..Placement::default() },
        };
        // Opaque black is not ink. A heavy face adds a blue accent and a
        // light face in the other strip has the lowest green descender.
        let mut pixels = [0, 0, 0, 255].repeat(36);
        pixels[2 * 4 + 2] = 1;
        pixels[33 * 4 + 1] = 1;
        trim_masks(std::slice::from_mut(&mut slot), Stages::Sampled(5), 1., &pixels, 2, (40, 12));
        assert_eq!(slot.placement.ink_rows, Some((10., 18.)));
    }

    #[test]
    fn premultiplying_scales_colour_by_alpha_and_leaves_opaque_pixels() {
        // Coverage drawn in white comes back from `getImageData` as white with alpha: premultiplied,
        // the red channel is the coverage again.
        let mut pixels = [255, 255, 255, 128, 200, 100, 50, 255, 90, 60, 30, 0];
        premultiply(&mut pixels);
        assert_eq!(pixels, [128, 128, 128, 128, 200, 100, 50, 255, 0, 0, 0, 0]);
    }
}
