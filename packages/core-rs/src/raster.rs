//! Rasterize glyph outlines into shared GPU pages, with CPU masks for small symbols.
mod geometry;
mod native;
use crate::layout::{Ink, LineLayout, Rect};
use crate::weights::Stages;
pub(crate) use geometry::Geometry;
const MAX_TEXTURE_WIDTH: f32 = 4096.;
const GAP: f32 = 2.;
/// The whole cell is dirty even if a glyph draw replaces all its previous ink.
pub(crate) struct MaskEdit {
    pub rect: [u32; 4],
    pub clear: bool,
}

/// A line's glyphs, ready to be placed on a page. Nothing is copied until
/// the destination is known.
pub struct Batch<'a> {
    layout: &'a LineLayout,
    stamps: &'a [native::Stamp],
    /// Everything drawn so far, and which parts of it this line needs.
    records: &'a [[u32; 4]],
    parts: &'a [std::ops::Range<u32>],
}

pub enum Pixels<'a> {
    Rgba(Vec<u8>, u32, u32),
    Outlines(Batch<'a>, u32, u32),
}
impl Pixels<'_> {
    pub fn size(&self) -> (u32, u32) {
        match self {
            Self::Rgba(_, w, h) | Self::Outlines(_, w, h) => (*w, *h),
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
    fn patch_line(
        &mut self,
        layout: &mut LineLayout,
        dpr: f32,
        gpu: &mut crate::gpu::Gpu,
        texture: &mut crate::gpu::LineTexture,
    ) -> bool {
        if layout.paint_state.is_some() && layout.slots.iter().any(|s| s.placement.mask_weight.is_nan()) {
            return false;
        }
        if !layout.slots.iter().any(|s| s.placement.cell.0 != 0) {
            return false;
        }
        let mut edits = Vec::new();
        if self.masks.prepare(layout, dpr, true, Some(&mut edits)).is_none() {
            return false;
        }
        if edits.is_empty() {
            return true;
        }
        let Some(batch) = self.masks.batch(layout) else {
            return false;
        };
        gpu.patch_line(texture, batch, edits)
    }

    /// A failed patch must still produce the new line in this frame. A
    /// resize, seek to an unresident line or DPI change takes draw_line
    /// instead, so it never inherits cells from an unrelated allocation.
    pub fn refresh_line(
        &mut self,
        layout: &mut LineLayout,
        dpr: f32,
        gpu: &mut crate::gpu::Gpu,
        mut texture: crate::gpu::LineTexture,
    ) -> Option<crate::gpu::LineTexture> {
        if self.patch_line(layout, dpr, gpu, &mut texture) {
            return Some(texture);
        }
        let height = texture.height;
        gpu.release(texture);
        let pixels = self.rasterize(layout, dpr, gpu, Packing::Repack { height })?;
        let uploaded = gpu.upload_line(pixels);
        if uploaded.is_some() || gpu.needs_page_reset() {
            return uploaded;
        }
        // A wider allocation might not fit a fragmented page.
        let compact = self.draw_line(layout, dpr, gpu)?;
        gpu.upload_line(compact)
    }

    /// Pack each slot and prepare its pixels or outlines for the selected GPU backend.
    pub fn draw_line<'a>(
        &'a mut self,
        layout: &'a mut LineLayout,
        dpr: f32,
        gpu: &crate::gpu::Gpu,
    ) -> Option<Pixels<'a>> {
        self.rasterize(layout, dpr, gpu, Packing::Gpu)
    }

    fn rasterize<'a>(
        &'a mut self,
        layout: &'a mut LineLayout,
        dpr: f32,
        gpu: &crate::gpu::Gpu,
        packing: Packing,
    ) -> Option<Pixels<'a>> {
        let page_width = gpu.packing_width();
        if layout.slots.is_empty() {
            return None;
        }
        let native_only =
            layout.slots.iter().all(|slot| matches!(slot.ink, Ink::Native(..) | Ink::Ring | Ink::Pill { .. }));
        if native_only && gpu.is_ready() && self.masks.prepare(layout, dpr, true, None).is_some() {
            let (w, h) = pack(layout, dpr, page_width, packing);
            // The borrow checker would hold a returned batch past this block.
            if self.masks.batch(layout).is_some() {
                return Some(Pixels::Outlines(self.masks.batch(layout)?, w as u32, h as u32));
            }
        }
        self.masks.prepare(layout, dpr, false, None)?;
        let (width, height) = pack(layout, dpr, page_width, Packing::Cpu);
        let (w, h) = (width as u32, height as u32);
        let mut pixels = self.masks.draw(layout, w, h)?;
        for slot in &layout.slots {
            if !matches!(slot.ink, Ink::Note | Ink::Dots { .. }) {
                continue;
            }
            let p = &slot.placement;
            let rect = slot.rect;
            let side = rect.w * dpr;
            let x0 = p.tex.0 + rect.x * dpr - p.origin.0;
            let y0 = p.tex.1 + rect.y * dpr - p.origin.1;

            for y in y0.floor() as u32..((y0 + side).ceil() as u32).min(h) {
                for x in x0.floor() as u32..((x0 + side).ceil() as u32).min(w) {
                    let u = (x as f32 + 0.5 - x0) * 24. / side;
                    let v = (y as f32 + 0.5 - y0) * 24. / side;
                    let distance = if let Ink::Dots { radius, spacing } = slot.ink {
                        let x = (u - 12.).abs();
                        x.min((x - spacing).abs()).hypot(v - 12.) - radius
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

#[derive(Clone, Copy)]
enum Packing {
    Cpu,
    Gpu,
    Repack { height: u32 },
}

/// Shelf-packs the slots of a line, rows left to right. Each slot's origin is a whole device pixel
/// in line space so that, drawn at rest, every texel lands on one device pixel.
fn pack(layout: &mut LineLayout, dpr: f32, page_width: u32, packing: Packing) -> (f32, f32) {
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
            if !matches!(packing, Packing::Cpu) && layout.stages == Stages::Exact && slot.weighted() {
                // On a repack, remember the space each glyph has already
                // needed. Alternating wide glyphs otherwise evict each other.
                let old = if matches!(packing, Packing::Repack { .. }) { slot.placement.cell } else { (0, 0) };
                let cell = (old.0.max(w as u32 + 3), old.1.max(h as u32 + 2));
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
    // Extra space for old weights must not add shelves or force a
    // page resize. Retry with compact cells when the line is too long.
    if let Packing::Repack { height } = packing {
        if y + shelf_height > height as f32 || used_width > page_width as f32 {
            return pack(layout, dpr, page_width, Packing::Gpu);
        }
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

#[cfg(test)]
#[test]
fn alternating_weights_reuse_cells_without_growing_tall_lines() {
    use crate::layout::native::Typesetter;
    use crate::model::Lyric;
    let theme = crate::program::ThemeProgram::from_stylesheet("").theme(10.);
    let lyric = Lyric { words: "ab".into(), duration_ms: 1000., ..Default::default() };
    let song = crate::song::build_song(&[lyric], &[], &Default::default(), &theme.settings, Default::default());
    let mut engine = Typesetter::bundled();
    engine.measure(640., false, &song, &theme).unwrap();
    let mut layout = engine.take_line(0, &song.lines[0], &theme).unwrap();
    layout.stages = Stages::Exact;
    layout.slots = vec![layout.slots[0].clone(); 2];
    let widths = |layout: &mut LineLayout, widths: [f32; 2]| {
        for (slot, w) in layout.slots.iter_mut().zip(widths) {
            slot.margin = 0.;
            slot.placement.has_weight_axis = true;
            slot.placement.crop = Some(Rect { w, h: 10., ..Default::default() });
        }
    };
    widths(&mut layout, [20., 10.]);
    assert_eq!(pack(&mut layout, 1., 64, Packing::Gpu), (40., 12.));
    widths(&mut layout, [10., 20.]);
    assert_eq!(pack(&mut layout, 1., 64, Packing::Repack { height: 12 }), (50., 12.));
    assert!(layout.slots.iter().all(|s| s.placement.cell == (23, 12)));
    // There is room for both current outlines on one shelf, but not
    // both historical maxima. Keep the current ones without clipping.
    assert_eq!(pack(&mut layout, 1., 40, Packing::Repack { height: 12 }), (40., 12.));
    assert_eq!(layout.slots[0].placement.cell, (13, 12));
    assert_eq!(layout.slots[1].placement.cell, (23, 12));
    assert_eq!(layout.slots[1].placement.tex, (15., 0.));
}
