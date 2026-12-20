//! Sample variable outlines into RGB triples, or rasterize the requested
//! weight directly. Shaping, advances and wrapping stay at the base weight.
pub(crate) mod edges;
use crate::layout::native::GlyphSource;
use crate::layout::{Ink, LineLayout, Rect};
use crate::weights::Stages;
use std::{
    collections::HashMap,
    rc::{Rc, Weak},
};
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

/// One axis, two sizes. The layout size determines the advance offset.
/// The clamped device size determines the outline. The position and phase
/// are applied separately for each occurrence of this glyph.
#[derive(Clone, Copy, PartialEq, Eq)]
struct SampleKey {
    font: [u64; 2],
    device_size: u32,
    layout_size: u32,
    base: Option<i16>,
    coord: i16,
    glyph: u16,
}

impl SampleKey {
    // Spread nearby weights of one glyph and different glyphs at one weight.
    // A collision just replaces an entry. Check the entire key on lookup.
    fn index(self) -> usize {
        let pair = (self.glyph as u32) << 16 | self.coord as u16 as u32;
        (pair.wrapping_mul(0x9e37_79b9) >> (u32::BITS - Samples::COUNT.ilog2())) as usize
    }
}

/// A new exact weight needs a fresh outline, but the advance used
/// to centre it belongs to the original shaped glyph.
#[derive(Default)]
struct Advances(Vec<Option<(SampleKey, f32)>>);

impl Advances {
    const COUNT: usize = 128;

    fn get_or_insert(&mut self, sample: Option<SampleKey>, measure: impl FnOnce() -> f32) -> f32 {
        let Some(mut key) = sample else { return measure() };
        key.coord = 0;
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
fn base_advance_is_shared_only_across_samples_of_the_same_glyph() {
    let mut widths = Advances::default();
    let key = SampleKey { font: [13, 0], device_size: 60, layout_size: 30, base: Some(120), coord: 900, glyph: 4 };
    for other in [
        SampleKey { base: Some(24), ..key },
        SampleKey { base: None, ..key },
        SampleKey { glyph: key.glyph + Advances::COUNT as u16, ..key },
        SampleKey { font: [13, 1], ..key },
        SampleKey { layout_size: 40, ..key },
    ] {
        assert_eq!(widths.get_or_insert(Some(key), || 7.), 7.);
        assert_eq!(widths.get_or_insert(Some(SampleKey { coord: 500, ..key }), || panic!()), 7.);
        assert_eq!(widths.get_or_insert(Some(other), || 8.), 8.);
    }
    assert_eq!(widths.get_or_insert(None, || 5.), 5.);
}

#[derive(Clone)]
struct Sample {
    key: SampleKey,
    delta: f32,
    path: Weak<edges::Path>,
}

/// Repeated exact weights can skip both font metrics and point scaling.
/// Only allocate the table for animated, single-axis outlines. It must
/// never keep edge buffers alive past the normal outline cache eviction.
#[derive(Default)]
struct Samples(Vec<Option<Sample>>);

impl Samples {
    const COUNT: usize = 16_384;

    fn get(&self, key: SampleKey, now: u32) -> Option<(f32, Rc<edges::Path>)> {
        let sample = self.0.get(key.index())?.as_ref()?;
        if sample.key != key {
            return None;
        }
        let path = sample.path.upgrade()?;
        path.last_used.set(now);
        Some((sample.delta, path))
    }

    fn insert(&mut self, key: SampleKey, delta: f32, path: &Rc<edges::Path>) {
        if self.0.is_empty() {
            self.0.resize(Self::COUNT, None);
        }
        self.0[key.index()] = Some(Sample { key, delta, path: Rc::downgrade(path) });
    }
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
    face: Option<Face>,
    samples: Samples,
    base_advances: Advances,
    scale: ScaleContext,
    outline: Outline,
    scratch: Scratch,
    cache: HashMap<Key, Rc<Image>>,
    #[cfg(target_arch = "wasm32")]
    system: HashMap<(char, u32, u32, u32), Rc<Image>>,
    bytes: usize,
    paths: edges::Paths,
    pen: edges::Pen,
    templates: edges::variable::Templates,
    coords: Vec<skrifa::instance::NormalizedCoord>,
}

impl Masks {
    fn clear_images(&mut self) {
        self.cache.clear();
        #[cfg(target_arch = "wasm32")]
        self.system.clear();
        self.bytes = 0;
    }

    fn image(&mut self, font: FontRef<'_>, key: Key) -> &Rc<Image> {
        self.paths.reserve_images();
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
    ) -> Option<Vec<Stamp>> {
        let mut stamps = Vec::with_capacity(layout.slots.len());
        let mut direct = layout.exact_weights.iter();
        // Consecutive clusters normally use the same face. Looking up tables
        // twice per alternate weight costs more than a cached outline.
        let mut face = None;
        let mut outlines = None;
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
                    outlines = None;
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
            let start = stamps.len();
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
                    let repeat = coord.filter(|_| {
                        gpu && changed.is_some() && axes == 1 && weight != shape.weight && shape.coords.len() <= 1
                    });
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
                        let sample_key = repeat.map(|coord| SampleKey {
                            font: id,
                            device_size: key.size,
                            layout_size: shape.size.to_bits(),
                            base: shape.coords.first().copied(),
                            coord,
                            glyph,
                        });
                        let hit = sample_key.and_then(|key| self.samples.get(key, self.paths.clock));
                        let delta = if let Some((delta, _)) = &hit {
                            *delta
                        } else if weight != shape.weight {
                            let width = self.base_advances.get_or_insert(sample_key, || {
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
                            let sample = advances.get_or_insert_with(|| {
                                metrics.materialize_glyph_metrics(&font, &key.coords).scale(shape.size)
                            });
                            (width - sample.advance_width(glyph)) * 0.5
                        } else {
                            0.
                        };
                        let gx = gx + delta;
                        // Chromium places advances at subpixel positions. Keep four
                        // horizontal coverage variants per glyph, sharing every line.
                        let quarter = ((x + gx) * dpr * 4.).round() as i32;
                        let phase = (quarter & 3) as u8;
                        let glyph = if let Some((_, path)) = hit {
                            Glyph::Edges(path, phase)
                        } else if gpu {
                            let path = self.path(font, &key, &mut outlines, changed.is_some())?;
                            if let Some(key) = sample_key {
                                self.samples.insert(key, delta, &path);
                            }
                            Glyph::Edges(path, phase)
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
                        let coverage = if sampled { Coverage::Weight(channel as u8) } else { Coverage::All };
                        stamps.push(Stamp { index, glyph, left, top, strip, coverage });
                    }
                }
            }
            let bounds = bounds.unwrap_or_default();
            let stamp = match &stamps[start..] {
                [Stamp { glyph: Glyph::Edges(path, phase), coverage: Coverage::All, .. }] => {
                    path.stamp | u64::from(*phase)
                }
                _ => 0,
            };
            let old = std::mem::replace(&mut slot.placement.mask_stamp, stamp);
            let overwrite = patch.is_some() && stamp != 0 && old != 0 && slot.placement.crop == Some(bounds);
            if overwrite {
                if stamp == old {
                    stamps.truncate(start);
                    continue;
                }
                // The single new glyph covers exactly the old quad, including
                // fully transparent pixels. Replace the old mask in that draw.
                stamps[start].coverage = Coverage::Replace;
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
        Some(stamps)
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
    Edges(Rc<edges::Path>, u8),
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

pub fn draw(layout: &LineLayout, stamps: &[Stamp], w: u32, h: u32) -> Option<Vec<u8>> {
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
