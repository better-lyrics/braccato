//! Sample variable outlines into RGB triples, or rasterize the requested
//! weight directly. Shaping, advances and wrapping stay at the base weight.
#[cfg(feature = "gpu-raster")]
pub(crate) mod edges;
use crate::layout::{Ink, LineLayout, Rect};
use crate::weights::Stages;
use std::{collections::HashMap, rc::Rc};
use swash::{
    proxy::MetricsProxy,
    scale::{image::Image, outline::Outline, ScaleContext},
    zeno::{Mask, Origin, Scratch},
    FontRef,
};

#[derive(Hash, PartialEq, Eq)]
struct Key {
    font: [u64; 2],
    size: u32,
    coords: Vec<i16>,
    glyph: u16,
    phase: u8,
}

#[derive(Default)]
pub struct Masks {
    scale: ScaleContext,
    outline: Outline,
    scratch: Scratch,
    cache: HashMap<Key, Rc<Image>>,
    bytes: usize,
    #[cfg(feature = "gpu-raster")]
    paths: HashMap<Key, Rc<edges::Path>>,
    #[cfg(feature = "gpu-raster")]
    path_bytes: usize,
}

impl Masks {
    fn image(&mut self, font: FontRef<'_>, key: Key) -> &Rc<Image> {
        if self.bytes > 8 * 1024 * 1024 || self.cache.len() >= 8192 {
            self.cache.clear();
            self.bytes = 0;
        }
        self.cache.entry(key).or_insert_with_key(|key| {
            let mut scaler = self
                .scale
                .builder_with_id(font, key.font)
                .size(f32::from_bits(key.size))
                .normalized_coords(&key.coords)
                .build();
            // Only alpha outlines enter the atlas. Avoid linking the generic
            // renderer's bitmap decoders and colour-layer compositing paths.
            if !scaler.scale_outline_into(key.glyph, &mut self.outline) {
                return Rc::new(Image::default());
            }
            // Zeno needs the measured height before computing bottom-left placement.
            let mut image = Image::default();
            let offset = swash::zeno::Vector::new(key.phase as f32 * 0.25, 0.);
            image.placement = Mask::with_scratch(self.outline.path(), &mut self.scratch)
                .origin(Origin::BottomLeft)
                .offset(offset)
                .render_offset(offset)
                .inspect(|format, w, h| image.data.resize(format.buffer_size(w, h), 0))
                .render_into(&mut image.data, None);
            self.bytes += image.data.len();
            Rc::new(image)
        })
    }

    /// Find the union of ink across weight samples before allocating atlas space.
    /// Keep a texel apron for linear filtering even at fractional device scales.
    pub fn prepare(
        &mut self,
        layout: &mut LineLayout,
        dpr: f32,
        #[cfg(feature = "gpu-raster")] gpu: bool,
        #[cfg(feature = "gpu-raster")] mut patch: Option<&mut Vec<[u32; 4]>>,
    ) -> Option<Vec<Stamp>> {
        let mut stamps = Vec::with_capacity(layout.slots.len());
        let mut direct = layout.exact_weights.iter();
        // Consecutive clusters normally use the same face. Looking up tables
        // twice per alternate weight costs more than a cached outline.
        let mut face = None;
        for (index, slot) in layout.slots.iter_mut().enumerate() {
            let Ink::Native(shape, x, baseline) = &slot.ink else { continue };
            // In native layout each weighted slot is one shaped cluster or joined run.
            // Consume its weight even if its mask can stay on the page.
            #[cfg(feature = "gpu-raster")]
            let changed = if patch.is_some() {
                if !slot.placement.has_weight_axis {
                    continue;
                }
                let target = *direct.next()?;
                if target == slot.placement.mask_weight {
                    continue;
                }
                Some(target)
            } else {
                None
            };
            #[cfg(not(feature = "gpu-raster"))]
            let changed: Option<f32> = None;
            let id = [shape.font.data.id(), shape.font.index as u64];
            let (font, axis, axes, metrics) = match face {
                Some((prev, info)) if prev == id => info,
                _ => {
                    let font = FontRef::from_index(shape.font.data.as_ref(), shape.font.index as usize)?;
                    let mut variations = font.variations();
                    let axes = variations.len();
                    let axis = variations.find(|a| a.tag() == swash::tag_from_bytes(b"wght"));
                    let info = (font, axis, axes, MetricsProxy::from_font(&font));
                    face = Some((id, info));
                    info
                }
            };
            let variable =
                shape.dynamic_weight && axis.is_some() && matches!(slot.owner, crate::layout::Owner::Part(_));
            slot.placement.has_weight_axis = variable;
            let mut bounds: Option<Rect> = None;
            let sampled = variable && layout.stages != Stages::Exact;
            let strips = if sampled { layout.stages.strips() } else { 1 };
            let requested = if variable && !sampled {
                changed.or_else(|| direct.next().copied()).unwrap_or(shape.weight)
            } else {
                shape.weight
            };
            #[cfg(feature = "gpu-raster")]
            {
                let old = std::mem::replace(&mut slot.placement.mask_weight, requested);
                // Swash uses normalized coordinates for both metrics and outlines.
                // Never quantize an exact weight beyond the font's own precision.
                if changed.is_some()
                    && old != shape.weight
                    && requested != shape.weight
                    && axis.is_some_and(|a| a.normalize(old) == a.normalize(requested))
                {
                    continue;
                }
            }
            for strip in 0..strips {
                let weights =
                    if sampled { layout.stages.triple(shape.weight.clamp(100., 900.), strip) } else { [requested; 3] };
                for (channel, &weight) in weights.iter().take(if sampled { 3 } else { 1 }).enumerate() {
                    let mut coords = shape.coords.clone();
                    if let Some(axis) = &axis {
                        coords.resize(axes, 0);
                        coords[axis.index()] = axis.normalize(weight);
                    }
                    // Keep each alternate outline centred on its original advance.
                    // In particular, heavy variable glyphs often grow on the right.
                    let advances = (weight != shape.weight).then(|| {
                        (
                            metrics.materialize_glyph_metrics(&font, &shape.coords).scale(shape.size),
                            metrics.materialize_glyph_metrics(&font, &coords).scale(shape.size),
                        )
                    });
                    for &(glyph, gx, gy) in &shape.glyphs {
                        let delta = advances.map_or(0., |(rest, sample)| {
                            (rest.advance_width(glyph) - sample.advance_width(glyph)) * 0.5
                        });
                        let gx = gx + delta;
                        // Chromium places advances at subpixel positions. Keep four
                        // horizontal coverage variants per glyph, sharing every line.
                        let quarter = ((x + gx) * dpr * 4.).round() as i32;
                        let key = Key {
                            phase: (quarter & 3) as u8,
                            font: id,
                            size: (shape.size * dpr).clamp(1., 512.).to_bits(),
                            coords: coords.clone(),
                            glyph,
                        };
                        #[cfg(feature = "gpu-raster")]
                        let glyph = if gpu {
                            let phase = key.phase;
                            Glyph::Edges(self.path(font, key)?, phase)
                        } else {
                            Glyph::Mask(self.image(font, key).clone())
                        };
                        #[cfg(not(feature = "gpu-raster"))]
                        let glyph = Glyph::Mask(self.image(font, key).clone());
                        let p = match &glyph {
                            Glyph::Mask(img) => img.placement,
                            #[cfg(feature = "gpu-raster")]
                            Glyph::Edges(path, phase) => path.placement(*phase),
                        };
                        if p.width == 0 || p.height == 0 {
                            continue;
                        }
                        let left = (quarter >> 2) as f32 + p.left as f32;
                        let top = ((baseline + gy) * dpr).round() - p.top as f32;
                        let rect = Rect {
                            x: (left - 1.) / dpr,
                            y: (top - 1.) / dpr,
                            w: (p.width + 2) as f32 / dpr,
                            h: (p.height + 2) as f32 / dpr,
                        };
                        bounds = Some(bounds.map_or(rect, |b| b.union(&rect)));
                        stamps.push(Stamp { index, glyph, left, top, channel, strip, variable: sampled });
                    }
                }
            }
            let bounds = bounds.unwrap_or_default();
            slot.placement.crop = Some(bounds);
            #[cfg(feature = "gpu-raster")]
            if let Some(clears) = patch.as_deref_mut() {
                let p = &mut slot.placement;
                let (w, h) = p.cell;
                let (ox, oy, width, height) = super::mask_bounds(bounds, slot.margin, dpr);
                if w == 0 || h == 0 || width > w as f32 || height > h as f32 {
                    return None;
                }
                p.origin = (ox, oy);
                let (x, y) = (p.tex.0 as u32, p.tex.1 as u32);
                // Adjacent dirty clusters share a clear. Never cross a shelf or
                // include the cell of an unchanged cluster.
                if let Some(last) = clears.last_mut() {
                    if last[1] == y && last[0] + last[2] + super::GAP as u32 == x {
                        last[2] = x + w - last[0];
                        last[3] = last[3].max(h);
                        continue;
                    }
                }
                clears.push([x, y, w, h]);
            }
        }
        Some(stamps)
    }
}

enum Glyph {
    Mask(Rc<Image>),
    #[cfg(feature = "gpu-raster")]
    Edges(Rc<edges::Path>, u8),
}

pub struct Stamp {
    index: usize,
    glyph: Glyph,
    left: f32,
    top: f32,
    channel: usize,
    strip: usize,
    variable: bool,
}

pub fn draw(layout: &LineLayout, stamps: &[Stamp], w: u32, h: u32) -> Option<Vec<u8>> {
    let len = w.checked_mul(h).and_then(|n| n.checked_mul(4)).filter(|n| *n <= 64 * 1024 * 1024)?;
    let mut rgba = vec![0u8; len as usize];
    for stamp in stamps {
        let placement = layout.slots[stamp.index].placement;
        let x = (placement.tex.0 + stamp.left - placement.origin.0) as usize;
        let y =
            (placement.tex.1 + stamp.top - placement.origin.1 + stamp.strip as f32 * placement.weight_stride) as usize;
        #[cfg(feature = "gpu-raster")]
        let Glyph::Mask(image) = &stamp.glyph
        else {
            return None;
        };
        #[cfg(not(feature = "gpu-raster"))]
        let Glyph::Mask(image) = &stamp.glyph;
        let width = image.placement.width as usize;
        let channel = stamp.channel;
        for (row, source) in image.data.chunks_exact(width).enumerate() {
            let start = ((y + row) * w as usize + x) * 4;
            let dest = rgba.get_mut(start..start + width * 4)?;
            for (pixel, a) in dest.as_chunks_mut::<4>().0.iter_mut().zip(source) {
                pixel[channel] = pixel[channel].saturating_add(*a);
                if !stamp.variable {
                    pixel[1] = pixel[0];
                    pixel[2] = pixel[0];
                }
                pixel[3] = 255;
            }
        }
    }
    Some(rgba)
}

#[cfg(test)]
#[test]
#[ignore = "set BRACCATO_TEST_FONTS to a path list starting with a Latin font"]
fn outline_masks_match_swash_coverage_and_baseline() {
    use swash::scale::{Render, Source};
    let paths = std::env::var_os("BRACCATO_TEST_FONTS").unwrap();
    let mut data = std::fs::read(std::env::split_paths(&paths).next().unwrap()).unwrap();
    if data.starts_with(b"wOF2") {
        data = crate::layout::native::decode_web_font(&data).unwrap();
    }
    let font = FontRef::from_index(&data, 0).unwrap();
    let mut masks = Masks::default();
    let mut context = ScaleContext::new();
    let mut scaler = context.builder(font).size(32.5).build();
    for c in ['A', 'g', 'í'] {
        let glyph = font.charmap().map(c);
        assert_ne!(glyph, 0);
        let reference = Render::new(&[Source::Outline]).render(&mut scaler, glyph).unwrap();
        let actual =
            masks.image(font, Key { phase: 0, font: [0, 0], size: 32.5_f32.to_bits(), coords: Vec::new(), glyph });
        let a = actual.placement;
        let b = reference.placement;
        assert_eq!((a.left, a.top, a.width, a.height), (b.left, b.top, b.width, b.height));
        assert_eq!(actual.data, reference.data);
    }
}
