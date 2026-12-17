//! Rasterize glyph outlines into shared GPU pages, with CPU masks for small symbols.
mod native;
use crate::layout::{Ink, LineLayout, Rect};
use crate::weights::Stages;
pub(crate) use native::edges::{Batch, Geometry};
const MAX_TEXTURE_WIDTH: f32 = 4096.;
const GAP: f32 = 2.;
pub enum Pixels {
    Rgba(Vec<u8>, u32, u32),
    Edges(Batch, u32, u32),
}
impl Pixels {
    pub fn size(&self) -> (u32, u32) {
        match self {
            Self::Rgba(_, w, h) | Self::Edges(_, w, h) => (*w, *h),
        }
    }
}
#[derive(Default)]
pub struct Rasterizer {
    masks: native::Masks,
}
impl Rasterizer {
    /// Patch changed native clusters in their existing cells. Any failure
    /// requires the caller to repack the entire line before painting it.
    pub fn patch_line(
        &mut self,
        layout: &mut LineLayout,
        dpr: f32,
        gpu: &mut crate::gpu::Gpu,
        texture: &mut crate::gpu::LineTexture,
    ) -> bool {
        if !layout.slots.iter().any(|s| s.placement.cell.0 != 0) {
            return false;
        }
        let mut clears = Vec::new();
        let Some(stamps) = self.masks.prepare(layout, dpr, true, Some(&mut clears)) else {
            return false;
        };
        if clears.is_empty() {
            return true;
        }
        let Some(batch) = native::edges::batch(layout, stamps) else {
            return false;
        };
        gpu.patch_line(texture, batch, clears)
    }

    /// Pack each slot and prepare its pixels or outlines for the selected GPU backend.
    pub fn draw_line(&mut self, layout: &mut LineLayout, dpr: f32, gpu: &crate::gpu::Gpu) -> Option<Pixels> {
        let page_width = gpu.packing_width();
        if layout.slots.is_empty() {
            return None;
        }
        let native_only =
            layout.slots.iter().all(|slot| matches!(slot.ink, Ink::Native(..) | Ink::Ring | Ink::Pill { .. }));
        if let Some(stamps) =
            (native_only && gpu.supports_glyphs()).then(|| self.masks.prepare(layout, dpr, true, None)).flatten()
        {
            let (w, h) = pack(layout, dpr, page_width, true);
            if let Some(data) = native::edges::batch(layout, stamps) {
                return Some(Pixels::Edges(data, w as u32, h as u32));
            }
        }
        let masks = self.masks.prepare(layout, dpr, false, None)?;
        let (width, height) = pack(layout, dpr, page_width, false);
        let (w, h) = (width as u32, height as u32);
        if native_only {
            return Some(Pixels::Rgba(native::draw(layout, &masks, w, h)?, w, h));
        }

        let mut pixels = native::draw(layout, &masks, w, h)?;
        for slot in &layout.slots {
            if slot.ink != Ink::Note && slot.ink != Ink::Dots {
                continue;
            }
            let p = &slot.placement;
            let rect = slot.rect;
            let side = rect.w * dpr;
            let x0 = p.tex.0 + rect.x * dpr - p.origin.0;
            let y0 = p.tex.1 + rect.y * dpr - p.origin.1;
            let dot = slot.ink == Ink::Dots;
            for y in y0.floor() as u32..((y0 + side).ceil() as u32).min(h) {
                for x in x0.floor() as u32..((x0 + side).ceil() as u32).min(w) {
                    let u = (x as f32 + 0.5 - x0) * 24. / side;
                    let v = (y as f32 + 0.5 - y0) * 24. / side;
                    let distance = if dot {
                        ((u - 12.).hypot(v - 12.) - 3.)
                            .min((u - 4.).hypot(v - 12.) - 3.)
                            .min((u - 20.).hypot(v - 12.) - 3.)
                    } else {
                        ((u - 10.).hypot(v - 17.) - 4.)
                            .min((u - 13.).abs().max((v - 10.).abs() - 6.) - 1.)
                            .min((u - 15.).abs().max((v - 5.).abs() + 1.) - 3.)
                    };
                    let alpha = ((0.5 - distance * side / 24.).clamp(0., 1.) * 255.) as u8;
                    let at = ((y * w + x) * 4) as usize;
                    pixels[at] = alpha;
                    pixels[at + 3] = alpha;
                }
            }
        }
        Some(Pixels::Rgba(pixels, w, h))
    }
}
/// Shelf-packs the slots of a line, rows left to right. Each slot's origin is a whole device pixel
/// in line space so that, drawn at rest, every texel lands on one device pixel.
fn pack(layout: &mut LineLayout, dpr: f32, page_width: u32, _gpu: bool) -> (f32, f32) {
    let mut sizes: Vec<(f32, f32, f32, f32)> = Vec::with_capacity(layout.slots.len());
    for slot in &mut layout.slots {
        // Rounded backgrounds and rings are drawn by the GPU without a texture.
        if matches!(slot.ink, Ink::Ring | Ink::Pill { .. }) {
            sizes.push((0., 0., 0., 0.));
            continue;
        }
        let rect = slot.rect;
        let rect = slot.placement.crop.unwrap_or(rect);
        let (ox, oy, w, h) = mask_bounds(rect, slot.margin, dpr);
        let (w, h) = {
            // Leave a few device pixels for heavier outlines. A larger change
            // takes the normal packing path without clipping the new outline.
            if _gpu && layout.stages == Stages::Exact && slot.weighted() {
                let cell = (w as u32 + 3, h as u32 + 2);
                slot.placement.cell = cell;
                (cell.0 as f32, cell.1 as f32)
            } else {
                slot.placement.cell = (0, 0);
                (w, h)
            }
        };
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
