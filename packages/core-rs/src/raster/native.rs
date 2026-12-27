//! Sample variable outlines into RGB triples, or rasterize the requested
//! weight directly. Shaping, advances and wrapping stay at the base weight.
mod outline;
use super::Batch;
use crate::layout::native::GlyphSource;
use crate::layout::{Ink, LineLayout, Rect};
use crate::weights::Stages;
use std::{collections::HashMap, rc::Rc};
use swash::{
    proxy::{MetricsProxy, VariationsProxy},
    scale::{image::Image, outline::Outline, ScaleContext},
    zeno::{Mask, Origin, Scratch},
    FontRef,
};

#[derive(Clone, Default, Hash, PartialEq, Eq)]
struct Key {
    font: [u64; 2],
    size: u32,
    // Most variable fonts in playback have only a weight axis. Preserve all
    // coordinates for larger designs without allocating for every weight.
    coords: smallvec::SmallVec<[i16; 4]>,
    glyph: u16,
    phase: u8,
}

/// Advances centre a weighted outline on the shaped glyph. Both widths
/// recur across positions, phases and device pixel ratios.
#[derive(Default)]
struct Advances(Vec<Option<(AdvanceKey, f32)>>);

#[derive(Clone, Copy, PartialEq, Eq)]
struct AdvanceKey {
    font: [u64; 2],
    size: u32,
    coord: Option<i16>,
    glyph: u16,
}

impl Advances {
    const COUNT: usize = 128;

    fn get_or_insert(&mut self, key: Option<AdvanceKey>, measure: impl FnOnce() -> f32) -> f32 {
        let Some(key) = key else { return measure() };
        if self.0.is_empty() {
            self.0.resize(Self::COUNT, None);
        }
        let cell = &mut self.0[key.glyph as usize % Self::COUNT];
        if let Some((last, width)) = *cell {
            if last == key {
                return width;
            }
        }
        let width = measure();
        *cell = Some((key, width));
        width
    }
}

#[test]
fn base_advance_is_shared_only_across_weights_of_the_same_glyph() {
    let mut widths = Advances::default();
    let key = AdvanceKey { font: [13, 0], size: 30, coord: Some(120), glyph: 4 };
    for other in [
        AdvanceKey { coord: Some(24), ..key },
        AdvanceKey { coord: None, ..key },
        AdvanceKey { glyph: key.glyph + Advances::COUNT as u16, ..key },
        AdvanceKey { font: [13, 1], ..key },
        AdvanceKey { size: 40, ..key },
    ] {
        assert_eq!(widths.get_or_insert(Some(key), || 7.), 7.);
        assert_eq!(widths.get_or_insert(Some(key), || panic!()), 7.);
        assert_eq!(widths.get_or_insert(Some(other), || 8.), 8.);
    }
    assert_eq!(widths.get_or_insert(None, || 5.), 5.);
}

// Keep one face's table offsets between weight updates. The ID includes the
// face index for collections. Proxies own no slices into the font itself.
#[derive(Clone, Copy)]
struct Face {
    id: [u64; 2],
    offset: u32,
    key: swash::CacheKey,
    variations: VariationsProxy,
    metrics: MetricsProxy,
}

#[derive(Default)]
pub struct Masks {
    stamps: Vec<Stamp>,
    outlines: outline::Outlines,
    face: Option<Face>,
    base_advances: Advances,
    // The endpoints of each sampled triple recur across glyphs and lines.
    // Separate channels keep the low and high widths from evicting one another.
    sampled_advances: [Advances; 3],
    scale: ScaleContext,
    outline: Outline,
    scratch: Scratch,
    cache: HashMap<Key, Rc<Image>>,
    #[cfg(target_arch = "wasm32")]
    system: HashMap<(char, u32, u32, u32), Rc<Image>>,
    bytes: usize,
}

impl Masks {
    fn clear_images(&mut self) {
        self.cache.clear();
        #[cfg(target_arch = "wasm32")]
        self.system.clear();
        self.bytes = 0;
    }

    fn image(&mut self, font: FontRef<'_>, key: Key) -> &Rc<Image> {
        if self.bytes > 8 * 1024 * 1024 || self.cache.len() >= 8192 {
            self.clear_images();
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
        gpu: bool,
        mut patch: Option<&mut Vec<super::MaskEdit>>,
    ) -> Option<()> {
        self.stamps.clear();
        self.outlines.clear();
        let mut direct = layout.exact_weights.iter();
        // Consecutive clusters normally use the same face. Looking up tables
        // twice per alternate weight costs more than a cached outline.
        let mut face = None;
        let mut collection = None;
        let mut rest = None;
        let mut normalized = None;

        let mut key = Key::default();
        for (index, slot) in layout.slots.iter_mut().enumerate() {
            let Ink::Native(shape, x, baseline) = &slot.ink else { continue };
            // In native layout each weighted slot is one shaped cluster or joined run.
            // Consume its weight even if its mask can stay on the page.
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
            let id = [shape.font.data.id(), shape.font.index as u64];
            let (font, axis, axes, metrics) = match face {
                Some((prev, info)) if prev == id => info,
                _ => {
                    collection = None;
                    rest = None;
                    normalized = None;
                    let data = shape.font.data.as_ref();
                    let cached = match self.face {
                        Some(face) if face.id == id => face,
                        _ => {
                            let font = FontRef::from_index(data, shape.font.index as usize)?;
                            let face = Face {
                                id,
                                offset: font.offset,
                                key: font.key,
                                variations: VariationsProxy::from_font(&font),
                                metrics: MetricsProxy::from_font(&font),
                            };
                            self.face = Some(face);
                            face
                        }
                    };
                    let font = FontRef { data, offset: cached.offset, key: cached.key };
                    let mut variations = cached.variations.materialize(&font);
                    let axes = variations.len();
                    let axis = variations.find(|a| a.tag() == swash::tag_from_bytes(b"wght"));
                    let info = (font, axis, axes, cached.metrics);
                    face = Some((id, info));
                    info
                }
            };
            let variable =
                shape.dynamic_weight && axis.is_some() && matches!(slot.owner, crate::layout::Owner::Part(_));
            slot.placement.has_weight_axis = variable;
            let start = self.stamps.len();
            let mut bounds: Option<Rect> = None;
            let sampled = variable && layout.stages != Stages::Exact;
            let strips = if sampled { layout.stages.strips() } else { 1 };
            let requested = if variable && !sampled {
                changed.or_else(|| direct.next().copied()).unwrap_or(shape.weight)
            } else {
                shape.weight
            };
            let coord = if sampled {
                None
            } else {
                axis.map(|axis| match normalized {
                    Some((w, c)) if w == requested => c,
                    _ => {
                        let c = axis.normalize(requested);
                        normalized = Some((requested, c));
                        c
                    }
                })
            };
            {
                let old = std::mem::replace(&mut slot.placement.mask_weight, requested);
                let old_coord = std::mem::replace(&mut slot.placement.mask_coord, coord);
                // Swash uses normalized coordinates for both metrics and outlines.
                // Never quantize an exact weight beyond the font's own precision.
                if changed.is_some()
                    && old != shape.weight
                    && requested != shape.weight
                    && coord.is_some()
                    && coord == old_coord
                {
                    continue;
                }
            }
            for strip in 0..strips {
                let weights =
                    if sampled { layout.stages.triple(shape.weight.clamp(100., 900.), strip) } else { [requested; 3] };
                for (channel, &weight) in weights.iter().take(if sampled { 3 } else { 1 }).enumerate() {
                    key.font = id;
                    key.size = (shape.size * dpr).clamp(1., 512.).to_bits();
                    // A single weight axis replaces the entire coordinate vector.
                    if let (1, Some(axis)) = (axes, &axis) {
                        key.coords.resize(1, 0);
                        key.coords[0] = coord.unwrap_or_else(|| axis.normalize(weight));
                    } else {
                        key.coords.clear();
                        key.coords.extend_from_slice(&shape.coords);
                        if let Some(axis) = &axis {
                            key.coords.resize(axes, 0);
                            key.coords[axis.index()] = coord.unwrap_or_else(|| axis.normalize(weight));
                        }
                    }
                    // Keep each alternate outline centred on its original advance.
                    // In particular, heavy variable glyphs often grow on the right.
                    let repeat = axes == 1 && weight != shape.weight && shape.coords.len() <= 1;
                    let mut advances = None;
                    for &(source, gx, gy) in &shape.glyphs {
                        #[cfg(not(target_arch = "wasm32"))]
                        let GlyphSource::Font(glyph) = source;
                        #[cfg(target_arch = "wasm32")]
                        let glyph = match source {
                            GlyphSource::Font(id) => id,
                            GlyphSource::System(_) if gpu => return None,
                            GlyphSource::System(_) => 0,
                        };
                        key.glyph = glyph;
                        let delta = if weight != shape.weight {
                            let base = repeat.then(|| AdvanceKey {
                                font: id,
                                size: shape.size.to_bits(),
                                coord: shape.coords.first().copied(),
                                glyph,
                            });
                            let width = self.base_advances.get_or_insert(base, || {
                                let base = match rest {
                                    Some((size, coords, base)) if size == shape.size && coords == &shape.coords => base,
                                    _ => {
                                        let base =
                                            metrics.materialize_glyph_metrics(&font, &shape.coords).scale(shape.size);
                                        rest = Some((shape.size, &shape.coords, base));
                                        base
                                    }
                                };
                                base.advance_width(glyph)
                            });
                            let sample = (repeat && sampled).then(|| AdvanceKey {
                                font: id,
                                size: shape.size.to_bits(),
                                coord: key.coords.first().copied(),
                                glyph,
                            });
                            let alternate = self.sampled_advances[channel].get_or_insert(sample, || {
                                advances
                                    .get_or_insert_with(|| {
                                        metrics.materialize_glyph_metrics(&font, &key.coords).scale(shape.size)
                                    })
                                    .advance_width(glyph)
                            });
                            (width - alternate) * 0.5
                        } else {
                            0.
                        };
                        let gx = gx + delta;
                        // Chromium places advances at subpixel positions. Keep four
                        // horizontal coverage variants per glyph.
                        let quarter = ((x + gx) * dpr * 4.).round() as i32;
                        let phase = (quarter & 3) as u8;
                        let glyph = if gpu {
                            Glyph::Outline(self.outlines.draw(font, &key, phase, &mut collection, changed.is_some())?)
                        } else {
                            key.phase = phase;
                            let image = match source {
                                GlyphSource::Font(_) => self.image(font, key.clone()).clone(),
                                #[cfg(target_arch = "wasm32")]
                                GlyphSource::System(ch) => {
                                    let size = f32::from_bits(key.size);
                                    let advance = metrics
                                        .materialize_glyph_metrics(&font, &shape.coords)
                                        .scale(size)
                                        .advance_width(0);
                                    let id = (ch, key.size, advance.to_bits(), weight.to_bits());
                                    if let Some(mask) = self.system.get(&id) {
                                        mask.clone()
                                    } else if let Some(mask) = system_mask(ch, size, advance, weight) {
                                        if self.bytes > 8 * 1024 * 1024 || self.system.len() >= 2048 {
                                            self.clear_images();
                                        }
                                        self.bytes += mask.data.len();
                                        self.system.insert(id, mask.clone());
                                        mask
                                    } else {
                                        self.image(font, key.clone()).clone()
                                    }
                                }
                            };
                            Glyph::Mask(image)
                        };
                        let p = match &glyph {
                            Glyph::Mask(img) => img.placement,
                            Glyph::Outline(outline) => outline.placement,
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
                        let coverage = if sampled { Coverage::Weight(channel as u8) } else { Coverage::All };
                        self.stamps.push(Stamp { index, glyph, left, top, strip, coverage });
                    }
                }
            }
            let bounds = bounds.unwrap_or_default();
            let stamp = match &self.stamps[start..] {
                [Stamp { glyph: Glyph::Outline(outline), coverage: Coverage::All, .. }] => outline.stamp,
                _ => 0,
            };
            let old = std::mem::replace(&mut slot.placement.mask_stamp, stamp);
            let overwrite = patch.is_some() && stamp != 0 && old != 0 && slot.placement.crop == Some(bounds);
            if overwrite {
                if stamp == old {
                    self.stamps.truncate(start);
                    continue;
                }
                // The single new glyph covers exactly the old quad, including
                // fully transparent pixels. Replace the old mask in that draw.
                self.stamps[start].coverage = Coverage::Replace;
            }
            slot.placement.crop = Some(bounds);
            if let Some(edits) = patch.as_deref_mut() {
                let p = &mut slot.placement;
                let (w, h) = p.cell;
                if w == 0 || h == 0 {
                    return None;
                }
                if !overwrite {
                    p.origin = patch_origin(bounds, slot.margin, dpr, (w, h))?;
                }
                let (x, y) = (p.tex.0 as u32, p.tex.1 as u32);
                // Adjacent cells on a shelf can share an edit when they
                // agree about clearing. A replacement must stay separate.
                let clear = !overwrite;
                if let Some(edit) = edits.last_mut() {
                    let last = &mut edit.rect;
                    if edit.clear == clear && last[1] == y && last[0] + last[2] + super::GAP as u32 == x {
                        last[2] = x + w - last[0];
                        last[3] = last[3].max(h);
                        continue;
                    }
                }
                edits.push(super::MaskEdit { rect: [x, y, w, h], clear });
            }
        }
        Some(())
    }

    /// The glyphs `prepare` outlined, once their cells are packed.
    pub(super) fn batch<'a>(&'a self, layout: &'a LineLayout) -> Option<Batch<'a>> {
        let batch = Batch { layout, stamps: &self.stamps, records: &self.outlines.records };
        (!self.stamps.is_empty()).then_some(batch)
    }

    pub(super) fn draw(&self, layout: &LineLayout, w: u32, h: u32) -> Option<Vec<u8>> {
        draw(layout, &self.stamps, w, h)
    }
}

/// One glyph of a batch, in the shader's own terms.
pub(super) struct Instance<'a> {
    pub(super) rect: [u32; 4],
    /// Identifies its shape, whose records follow.
    pub(super) shape: u64,
    pub(super) records: &'a [[u32; 4]],
    /// Its channel, and how to read the outline.
    pub(super) info: u32,
}

impl<'a> Batch<'a> {
    pub(crate) fn len(&self) -> usize {
        self.stamps.len()
    }

    /// How many records its outlines have, counting repeated ones again.
    pub(super) fn size(&self) -> usize {
        self.glyphs().map(|glyph| glyph.records.len()).sum()
    }

    pub(super) fn glyphs(&self) -> impl Iterator<Item = Instance<'a>> {
        let Self { layout, stamps, records } = *self;
        stamps.iter().filter_map(move |stamp| {
            let Glyph::Outline(outline) = &stamp.glyph else { return None };
            let (x, y) = stamp.position(layout);
            let channel = match stamp.coverage {
                Coverage::Weight(index) => index.into(),
                Coverage::All => 3,
                Coverage::Replace => 4,
            };
            Some(Instance {
                rect: [x as u32, y as u32, outline.placement.width, outline.placement.height],
                shape: outline.stamp | 3,
                records: &records[outline.records.start as usize..outline.records.end as usize],
                info: channel | outline.info,
            })
        })
    }
}

/// The crop includes a transparent texel around the ink. Keep the same
/// origin as a full upload, but allow the trailing margin to shrink to one
/// device pixel before repacking every glyph in the line.
fn patch_origin(crop: Rect, margin: f32, dpr: f32, (w, h): (u32, u32)) -> Option<(f32, f32)> {
    let (ox, oy, width, height) = super::mask_bounds(crop, margin, dpr);
    // Crop edges come from integer texel positions divided by the DPR.
    // Round back to that grid when checking the remaining padding.
    if (width > w as f32 && (crop.right() * dpr).round() >= ox + w as f32)
        || (height > h as f32 && (crop.bottom() * dpr).round() >= oy + h as f32)
    {
        return None;
    }
    Some((ox, oy))
}

#[test]
fn fractional_scale_preserves_a_clear_texel_after_the_crop() {
    let dpr = 4. / 3.;
    let crop = Rect { x: -3. / dpr, y: 2. / dpr, w: 19. / dpr, h: 23. / dpr };
    assert_eq!(super::mask_bounds(crop, 1., dpr), (-5., 0., 23., 27.));
    assert_eq!(patch_origin(crop, 1., dpr, (23, 27)), Some((-5., 0.)));
    assert_eq!(patch_origin(crop, 1., dpr, (22, 26)), Some((-5., 0.)));
    assert_eq!(patch_origin(crop, 1., dpr, (21, 27)), None);
    assert_eq!(patch_origin(crop, 1., dpr, (23, 25)), None);
}

#[cfg(target_arch = "wasm32")]
fn system_mask(ch: char, size: f32, advance: f32, weight: f32) -> Option<Rc<Image>> {
    use wasm_bindgen::JsCast;
    use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};
    thread_local! {
        static CONTEXT: Option<CanvasRenderingContext2d> = (|| {
            let canvas: HtmlCanvasElement = web_sys::window()?.document()?.create_element("canvas").ok()?.dyn_into().ok()?;
            let options = js_sys::Object::new();
            js_sys::Reflect::set(&options, &"willReadFrequently".into(), &true.into()).ok()?;
            canvas.get_context_with_context_options("2d", &options).ok()??.dyn_into().ok()
        })();
    }
    CONTEXT.with(|context| {
        let context = context.as_ref()?;
        let canvas = context.canvas()?;
        let width = advance.max(size * 0.5);
        let em = size.min(width);
        let side = (size * 1.5).ceil() as u32;
        if canvas.width() < side {
            canvas.set_width(side);
        }
        if canvas.height() < side {
            canvas.set_height(side);
        }
        let extent = f64::from(side);
        context.clear_rect(0., 0., extent, extent);
        context.set_font(&format!("{weight:.0} {em}px sans-serif"));
        let top = ((size + em) * 0.5).ceil() as i32;
        context.fill_text_with_max_width(&ch.to_string(), 0., f64::from(top), f64::from(width)).ok()?;
        let pixels = context.get_image_data(0., 0., extent, extent).ok()?.data();
        Some(Rc::new(Image {
            placement: swash::zeno::Placement { width: side, height: side, left: 0, top },
            data: pixels.as_chunks::<4>().0.iter().map(|pixel| pixel[3]).collect(),
            ..Image::default()
        }))
    })
}

enum Glyph {
    Mask(Rc<Image>),
    Outline(outline::Outline),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Coverage {
    Weight(u8),
    All,
    Replace,
}

pub struct Stamp {
    index: usize,
    glyph: Glyph,
    left: f32,
    top: f32,
    strip: usize,
    coverage: Coverage,
}

impl Stamp {
    fn position(&self, layout: &LineLayout) -> (f32, f32) {
        let p = &layout.slots[self.index].placement;
        (p.tex.0 + self.left - p.origin.0, p.tex.1 + self.top - p.origin.1 + self.strip as f32 * p.weight_stride)
    }
}

fn draw(layout: &LineLayout, stamps: &[Stamp], w: u32, h: u32) -> Option<Vec<u8>> {
    let len = w.checked_mul(h).and_then(|n| n.checked_mul(4)).filter(|n| *n <= 64 * 1024 * 1024)?;
    let mut rgba = vec![0u8; len as usize];
    for stamp in stamps {
        let (x, y) = stamp.position(layout);
        let Glyph::Mask(image) = &stamp.glyph else {
            return None;
        };
        let width = image.placement.width as usize;
        let channel = match stamp.coverage {
            Coverage::Weight(index) => index as usize,
            _ => 0,
        };
        for (row, source) in image.data.chunks_exact(width).enumerate() {
            let start = ((y as usize + row) * w as usize + x as usize) * 4;
            let dest = rgba.get_mut(start..start + width * 4)?;
            for (pixel, a) in dest.as_chunks_mut::<4>().0.iter_mut().zip(source) {
                pixel[channel] = pixel[channel].saturating_add(*a);
                if stamp.coverage == Coverage::All {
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
        let actual = masks
            .image(font, Key { phase: 0, font: [0, 0], size: 32.5_f32.to_bits(), coords: Default::default(), glyph });
        let a = actual.placement;
        let b = reference.placement;
        assert_eq!((a.left, a.top, a.width, a.height), (b.left, b.top, b.width, b.height));
        assert_eq!(actual.data, reference.data);
    }
}

/// Two different glyphs, ready to draw.
#[cfg(test)]
pub(super) fn test_batch(check: impl FnOnce(&Batch)) {
    let mut layout = tests::single_glyph(&crate::program::ThemeProgram::default().theme(10.));
    layout.slots = vec![layout.slots[0].clone(); 2];
    let Ink::Native(shape, x, _) = &mut layout.slots[1].ink else { unreachable!() };
    (shape.size, *x) = (shape.size * 1.5, 40.);
    let mut masks = Masks::default();
    masks.prepare(&mut layout, 2., true, None).unwrap();
    check(&masks.batch(&layout).unwrap());
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn single_glyph(theme: &crate::theme::Theme) -> LineLayout {
        use crate::layout::native::Typesetter;

        let lyric = crate::model::Lyric { words: "W".into(), duration_ms: 1000., ..Default::default() };
        let song = crate::song::build_song(&[lyric], &[], &Default::default(), &theme.settings, Default::default());
        let mut fonts = Typesetter::bundled();
        fonts.measure(640., false, &song, theme).unwrap();
        fonts.take_line(0, &song.lines[0], theme).unwrap()
    }

    #[test]
    fn font_tables_follow_the_blob_and_collection_index() {
        use crate::layout::Ink;
        let mut layout = single_glyph(&crate::program::ThemeProgram::default().theme(10.));
        let Ink::Native(shape, ..) = &layout.slots[0].ink else { unreachable!() };
        let original = shape.font.clone();
        let mut other = original.clone();
        other.data = parley::fontique::Blob::new(std::sync::Arc::new(original.data.as_ref().to_vec()));
        let mut invalid = other.clone();
        invalid.index = u32::MAX;
        let mut masks = Masks::default();
        let mut sample = |font| {
            let Ink::Native(shape, ..) = &mut layout.slots[0].ink else { unreachable!() };
            shape.font = font;
            masks.prepare(&mut layout, 1., true, None)?;
            let face = masks.face?;
            Some((face.key, masks.stamps[0].left, masks.stamps[0].top))
        };
        let a = sample(original.clone()).unwrap();
        assert_eq!(a, sample(original.clone()).unwrap());
        let b = sample(other).unwrap();
        assert_ne!(a.0, b.0);
        assert!(sample(invalid).is_none());
        let again = sample(original).unwrap();
        assert_ne!(b.0, again.0);
        assert_eq!((a.1, a.2), (again.1, again.2));
    }

    #[test]
    fn sampled_weights_keep_their_own_widths_across_resizes() {
        use crate::layout::Ink;
        let mut theme = crate::program::ThemeProgram::default().theme(10.);
        theme.pulse.weight = 100.;
        let mut layout = single_glyph(&theme);
        let mut masks = Masks::default();
        for (count, weight, size, dpr) in
            [(3, 400., 30., 1.), (3, 400., 30., 1.25), (5, 650., 30., 1.25), (5, 650., 40., 1.25), (3, 400., 30., 1.)]
        {
            let Ink::Native(shape, ..) = &mut layout.slots[0].ink else { unreachable!() };
            shape.size = size;
            shape.weight = weight;
            layout.stages = Stages::Sampled(count);
            masks.prepare(&mut layout, dpr, true, None).unwrap();
            assert_eq!(masks.stamps.len(), layout.stages.strips() * 3);
            let mut fresh = Masks::default();
            fresh.prepare(&mut layout, dpr, true, None).unwrap();
            assert_eq!(shapes(&masks), shapes(&fresh));
        }
    }

    #[test]
    fn repeated_exact_weights_keep_each_phase_and_base_advance() {
        use crate::layout::{Ink, Owner};
        let mut theme = crate::program::ThemeProgram::default().theme(10.);
        theme.weight_stages = crate::weights::Stages::Exact;
        theme.pulse.weight = 100.;
        let mut layout = single_glyph(&theme);
        let weights = [777.5, 777.5, 777.5, 777.5, 323., 777.5, 777.5, 777.5];
        layout.slots = vec![layout.slots[0].clone(); weights.len()];
        for (i, slot) in layout.slots.iter_mut().enumerate() {
            slot.owner = Owner::Part(0);
            let Ink::Native(shape, x, _) = &mut slot.ink else { unreachable!() };
            *x = i as f32 * 48.25;
            shape.size = if i < 5 { 32. } else { 42. };
            shape.coords = vec![if i < 6 { 0 } else { 10000 }];
            slot.placement.cell = (96, 96);
            slot.placement.has_weight_axis = true;
        }
        layout.exact_weights = weights.to_vec();
        let mut masks = Masks::default();
        masks.prepare(&mut layout, 1., true, Some(&mut Vec::new())).unwrap();
        let patched = shapes(&masks);
        assert_eq!(patched.len(), weights.len());
        // Force re-evaluation even when the font coordinate already agrees.
        // The mask can stay only while both the phase and bounds agree too.
        for (x, expected) in [(0., 0), (0.25, 1), (1.25, 1), (1.25, 0), (0., 1)] {
            let slot = &mut layout.slots[0];
            let Ink::Native(_, left, _) = &mut slot.ink else { unreachable!() };
            *left = x;
            slot.placement.mask_weight = f32::NAN;
            slot.placement.mask_coord = None;
            let mut edits = Vec::new();
            masks.prepare(&mut layout, 1., true, Some(&mut edits)).unwrap();
            assert_eq!((masks.stamps.len(), edits.len()), (expected, expected));
        }
        let mut full = Masks::default();
        full.prepare(&mut layout, 1., true, None).unwrap();
        assert_eq!(shapes(&full), patched);
        let phases = patched.iter().fold(0, |phases, shape| phases | 1 << shape.2);
        assert_eq!(phases, 0b1111);
        layout.exact_weights[0] += 0.0001;
        masks.prepare(&mut layout, 1., true, Some(&mut Vec::new())).unwrap();
        assert!(masks.stamps.is_empty());
        // A changed outline at the same bounds replaces the old one in place.
        layout.slots[0].placement.mask_stamp ^= 8;
        layout.slots[0].placement.mask_weight = f32::NAN;
        layout.slots[0].placement.mask_coord = None;
        let mut edits = Vec::new();
        masks.prepare(&mut layout, 1., true, Some(&mut edits)).unwrap();
        assert_eq!(masks.stamps.len(), 1);
        assert_eq!(masks.stamps[0].coverage, Coverage::Replace);
        assert_eq!(edits.len(), 1);
        assert!(!edits[0].clear);
        // A smaller new quad cannot erase the border of a larger old one.
        let old = &mut layout.slots[0].placement;
        old.crop.as_mut().unwrap().w += 1.;
        old.mask_weight = f32::NAN;
        old.mask_coord = None;
        edits.clear();
        masks.prepare(&mut layout, 1., true, Some(&mut edits)).unwrap();
        assert_eq!(masks.stamps.len(), 1);
        assert_eq!(masks.stamps[0].coverage, Coverage::All);
        assert!(edits[0].clear);
        let Ink::Native(shape, _, _) = &mut layout.slots[0].ink else { unreachable!() };
        shape.glyphs.push(shape.glyphs[0]);
        for _ in 0..2 {
            layout.slots[0].placement.mask_weight = f32::NAN;
            layout.slots[0].placement.mask_coord = None;
            let mut edits = Vec::new();
            masks.prepare(&mut layout, 1., true, Some(&mut edits)).unwrap();
            assert_eq!(masks.stamps.len(), 2);
            assert_eq!(edits.len(), 1);
            assert!(edits[0].clear);
            assert_eq!(layout.slots[0].placement.mask_stamp, 0);
        }
    }

    #[test]
    fn a_line_holds_each_of_its_outlines_once() {
        let mut layout = single_glyph(&crate::program::ThemeProgram::default().theme(10.));
        let mut masks = Masks::default();
        masks.prepare(&mut layout, 2., true, None).unwrap();
        let one = masks.batch(&layout).unwrap().size();
        layout.slots = vec![layout.slots[0].clone(); 3000];
        masks.prepare(&mut layout, 2., true, None).unwrap();
        let batch = masks.batch(&layout).unwrap();
        assert_eq!((batch.len(), masks.outlines.records.len()), (3000, one));
        let mut geometry = crate::raster::Geometry::default();
        geometry.append(&batch, (0, 0), (1024, 1024), &[]);
        assert_eq!(geometry.pending.len(), 1 + 3000 + one);
    }

    /// Where each outline goes, its phase and its mask.
    fn shapes(masks: &Masks) -> Vec<(f32, f32, u64, Vec<u8>)> {
        let shape = |stamp: &Stamp| {
            let Glyph::Outline(outline) = &stamp.glyph else { unreachable!() };
            (stamp.left, stamp.top, outline.stamp & 3, outline.coverage(&masks.outlines.records))
        };
        masks.stamps.iter().map(shape).collect()
    }

    #[test]
    fn outlines_match_cpu_masks_at_every_phase() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts/noto-sans-latin-wght-normal.woff2");
        let data = crate::layout::native::decode_web_font(&std::fs::read(path).unwrap()).unwrap();
        let font = FontRef::from_index(&data, 0).unwrap();
        let axis = font.variations().find_by_tag(swash::tag_from_bytes(b"wght")).unwrap();
        let mut masks = Masks::default();
        for (size, weight) in [(27.25f32, 100.), (27.25, 900.), (51.382, 638.7856), (331.7, 250.)] {
            // The accented letters are composites, which only the scaler draws.
            for (i, c) in "AgíoW8@&Qß.|–".chars().enumerate() {
                let coords = smallvec::smallvec![axis.normalize(weight)];
                let phase = (i % 4) as u8;
                let mut key =
                    Key { phase: 0, font: [0, 0], size: size.to_bits(), coords, glyph: font.charmap().map(c) };
                masks.outlines.clear();
                let outline = masks.outlines.draw(font, &key, phase, &mut None, false).unwrap();
                key.phase = phase;
                let image = masks.image(font, key).clone();
                let [a, b] = [outline.placement, image.placement].map(|p| (p.left, p.top, p.width, p.height));
                assert_eq!(a, b, "{c} at {size} {weight}");
                for (got, want) in outline.coverage(&masks.outlines.records).iter().zip(&image.data) {
                    // Swash flattens curves more coarsely.
                    assert!(got.abs_diff(*want) <= 24, "{c} at {size} {weight}: {got} for {want}");
                }
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[ignore = "requires a native wgpu adapter"]
    fn replacements_erase_and_restore_coverage_without_clearing_the_cell() {
        use crate::gpu::{Gpu, Quad};
        use crate::raster::{MaskEdit, Pixels};
        let mut gpu = pollster::block_on(Gpu::offscreen()).unwrap();
        let mut theme = crate::program::ThemeProgram::default().theme(10.);
        theme.weight_stages = crate::weights::Stages::Exact;
        let mut layout = single_glyph(&theme);
        let Ink::Native(shape, ..) = &mut layout.slots[0].ink else { unreachable!() };
        let (font, glyph) = (shape.font.clone(), shape.glyphs[0].0);
        #[allow(irrefutable_let_patterns)]
        let GlyphSource::Font(glyph) = glyph
        else {
            unreachable!()
        };
        let font = FontRef::from_index(font.data.as_ref(), font.index as usize).unwrap();
        let axis = font.variations().find_by_tag(swash::tag_from_bytes(b"wght")).unwrap();
        let mut masks = Masks::default();
        let mut outline = |weight: f32| {
            let coords = smallvec::smallvec![axis.normalize(weight)];
            let key = Key { phase: 0, font: [0, 0], size: 40f32.to_bits(), coords, glyph };
            masks.outlines.clear();
            let outline = masks.outlines.draw(font, &key, 1, &mut None, true).unwrap();
            (outline, masks.outlines.records.clone())
        };
        let (w, h) = (64, 48);
        gpu.resize(w as f32, h as f32, 1.);
        for sampled in [false, true] {
            gpu.set_sampled_masks(sampled);
            let stamp = |outline: &outline::Outline, coverage| {
                [Stamp { index: 0, glyph: Glyph::Outline(outline.clone()), left: 0., top: 0., strip: 0, coverage }]
            };
            // Draw over a full cell first, so that nothing starts out clear.
            let (heavy, records) = outline(900.);
            layout.slots[0].placement = Default::default();
            let stamps = stamp(&heavy, Coverage::All);
            let batch = Batch { layout: &layout, stamps: &stamps, records: &records };
            let mut mask = gpu.upload_line(Pixels::Outlines(batch, w, h)).unwrap();
            let mut canvas = [Quad {
                rect: [0., 0., w as f32, h as f32],
                uv: [0., 0., w as f32, h as f32],
                unlit: [1.; 4],
                lit: [1.; 4],
                wave: [0., 0., Quad::TEXT, 0.],
                ..Default::default()
            }];
            mask.place(&mut canvas);
            for (weight, clear) in [(100., true), (900., true), (411.5, true), (100., true), (100., false)] {
                let (next, records) = outline(weight);
                let stamps = stamp(&next, if clear { Coverage::All } else { Coverage::Replace });
                let batch = Batch { layout: &layout, stamps: &stamps, records: &records };
                assert!(gpu.patch_line(&mut mask, batch, vec![MaskEdit { rect: [0, 0, w, h], clear }]));
                gpu.draw(&canvas, &[], &[], (0, 0), false);
                let pixels = gpu.readback().unwrap();
                let (want, p) = (next.coverage(&records), next.placement);
                for (i, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
                    let (x, y) = (i % w as usize, i / w as usize);
                    let inside = x < p.width as usize && y < p.height as usize;
                    let want = if inside { want[y * p.width as usize + x] } else { 0 };
                    assert!(pixel[3].abs_diff(want) <= 1, "{weight}: {} for {want} at {x}, {y}", pixel[3]);
                }
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[ignore = "requires a native wgpu adapter"]
    fn wide_masks_and_weights_land_anywhere_on_a_page() {
        use crate::gpu::{Gpu, Quad};
        use crate::raster::Pixels;
        let mut layout = single_glyph(&crate::program::ThemeProgram::default().theme(10.));
        layout.slots[0].placement = Default::default();
        let Ink::Native(shape, ..) = &layout.slots[0].ink else { unreachable!() };
        #[allow(irrefutable_let_patterns)]
        let (font, GlyphSource::Font(glyph)) = (shape.font.clone(), shape.glyphs[0].0) else {
            unreachable!()
        };
        let font = FontRef::from_index(font.data.as_ref(), font.index as usize).unwrap();
        let axis = font.variations().find_by_tag(swash::tag_from_bytes(b"wght")).unwrap();
        // Pages follow the canvas, so these are wider than they are tall.
        let (w, h) = (960, 256);
        let mut gpu = pollster::block_on(Gpu::offscreen()).unwrap();
        gpu.set_sampled_masks(true);
        gpu.resize(w as f32, h as f32, 1.);
        let mut masks = Masks::default();
        for size in [40f32, 160., 300.] {
            masks.outlines.clear();
            let stamps = [(500., 0), (100., 1), (900., 2)].map(|(weight, channel)| {
                let coords = smallvec::smallvec![axis.normalize(weight)];
                let key = Key { phase: 0, font: [0, 0], size: size.to_bits(), coords, glyph };
                let outline = masks.outlines.draw(font, &key, channel + 1, &mut None, true).unwrap();
                let (glyph, left) = (Glyph::Outline(outline), 100. * f32::from(channel));
                Stamp { index: 0, glyph, left, top: 3., strip: 0, coverage: Coverage::Weight(channel) }
            });
            let records = &masks.outlines.records;
            let mut upload = || {
                let batch = Batch { layout: &layout, stamps: &stamps, records };
                gpu.upload_line(Pixels::Outlines(batch, w, h)).unwrap()
            };
            let (first, mask) = (upload(), upload());
            assert!(first.spot() != mask.spot());
            for (stamp, side) in stamps.iter().zip([0., 1., -1.]) {
                let rect = [0., 0., w as f32, h as f32];
                let wave = [side, 0., Quad::TEXT, 0.];
                let mut canvas = [Quad { rect, uv: rect, unlit: [1.; 4], lit: [1.; 4], wave, ..Default::default() }];
                mask.place(&mut canvas);
                gpu.draw(&canvas, &[], &[], (0, 0), false);
                let pixels = gpu.readback().unwrap();
                let Glyph::Outline(outline) = &stamp.glyph else { unreachable!() };
                let (want, p) = (outline.coverage(records), outline.placement);
                for (i, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
                    let (x, y) = ((i % w as usize).wrapping_sub(stamp.left as usize), (i / w as usize).wrapping_sub(3));
                    let inside = x < p.width as usize && y < p.height as usize;
                    let want = if inside { want[y * p.width as usize + x] } else { 0 };
                    assert!(pixel[3].abs_diff(want) <= 1, "{:?}: {} for {want} at {x}, {y}", stamp.coverage, pixel[3]);
                }
            }
        }
    }
}
