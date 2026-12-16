//! Prepare the line segments consumed by both GPU coverage shaders.
//! Keep scaled outlines in font coordinates so all four x phases share an entry.
use super::{Glyph, Key, Masks, Stamp};
use crate::layout::LineLayout;
use std::{collections::HashMap, rc::Rc};
use swash::{
    scale::outline::Outline,
    zeno::{Command, PathData, Placement, Point},
    FontRef,
};

type Edge = [f32; 4];

pub(super) struct Path {
    edges: Vec<Edge>,
    min: Point,
    max: Point,
}

impl Path {
    pub(super) fn placement(&self, phase: u8) -> Placement {
        let dx = phase as f32 * 0.25;
        let left = (self.min.x + dx).floor();
        let top = self.max.y.ceil();
        Placement {
            left: left as i32,
            top: top as i32,
            width: ((self.max.x + dx).ceil() - left) as u32,
            height: (top - self.min.y.floor()) as u32,
        }
    }

    fn new(outline: &Outline) -> Option<Self> {
        let bounds = outline.bounds();
        let mut edges = Vec::with_capacity(outline.points().len().min(1024));
        let mut start = Point::default();
        let mut from = start;
        // The maximum deviation from each chord is bounded by max |P''| / (8 n²).
        let steps = |curvature: f32| (curvature / (8. * 0.05)).sqrt().ceil().clamp(1., 64.) as usize;
        for command in outline.path().commands() {
            let origin = from;
            let mut line = |to: Point| {
                if to.y != from.y {
                    edges.push([from.x, from.y, to.x, to.y]);
                }
                from = to;
            };
            match command {
                Command::MoveTo(p) => {
                    start = p;
                    from = p;
                }
                Command::LineTo(p) => line(p),
                Command::Close => line(start),
                Command::QuadTo(c, p) => {
                    let n = steps(2. * (origin - c * 2. + p).length());
                    for i in 1..=n {
                        let t = i as f32 / n as f32;
                        let s = 1. - t;
                        line(origin * (s * s) + c * (2. * s * t) + p * (t * t));
                    }
                }
                Command::CurveTo(c, d, p) => {
                    let n = steps(6. * (origin - c * 2. + d).length().max((c - d * 2. + p).length()));
                    for i in 1..=n {
                        let t = i as f32 / n as f32;
                        let s = 1. - t;
                        line(origin * (s * s * s) + c * (3. * s * s * t) + d * (3. * s * t * t) + p * (t * t * t));
                    }
                }
            }
            // Bound fragment loop cost. Unusually complex outlines use the CPU path.
            if edges.len() > 1024 {
                return None;
            }
        }
        let top = bounds.max.y.ceil();
        let height = top - bounds.min.y.floor();
        if !(0.0..=1024.).contains(&height) || bounds.width() > 1024. {
            return None;
        }
        Some(Self { edges: bands(&edges, top, height as usize)?, min: bounds.min, max: bounds.max })
    }
}

/// Each four-row band starts with an offset and count. A long edge can
/// cross several bands. Count first to avoid an allocation for each band.
fn bands(edges: &[Edge], top: f32, height: usize) -> Option<Vec<Edge>> {
    let count = height.div_ceil(4);
    let mut data = vec![[0.; 4]; count];
    let rows = |[_, a, _, b]: Edge| {
        let start = ((top - a.max(b)) as usize / 4).min(count);
        let end = (((top - a.min(b)) * 0.25).ceil() as usize).min(count);
        start..end
    };
    for &edge in edges {
        for i in rows(edge) {
            data[i][1] += 1.;
        }
    }
    let mut total = count;
    for band in &mut data {
        total += band[1] as usize;
        band[0] = total as f32;
    }
    if total > 8192 {
        return None;
    }
    data.resize(total, [0.; 4]);
    for &edge in edges {
        for i in rows(edge) {
            data[i][0] -= 1.;
            let index = data[i][0] as usize;
            data[index] = edge;
        }
    }
    Some(data)
}

impl Masks {
    pub(super) fn path(&mut self, font: FontRef<'_>, mut key: Key) -> Option<Rc<Path>> {
        key.phase = 0;
        if let Some(path) = self.paths.get(&key) {
            return Some(path.clone());
        }
        let mut scaler = self
            .scale
            .builder_with_id(font, key.font)
            .size(f32::from_bits(key.size))
            .normalized_coords(&key.coords)
            .build();
        if !scaler.scale_outline_into(key.glyph, &mut self.outline) {
            return None;
        }
        let path = Rc::new(Path::new(&self.outline)?);
        if self.path_bytes > 8 * 1024 * 1024 || self.paths.len() >= 8192 {
            self.paths.clear();
            self.path_bytes = 0;
        }
        self.path_bytes += path.edges.capacity() * size_of::<Edge>();
        self.paths.insert(key, path.clone());
        Some(path)
    }
}

// Two records per instance followed by shared edge lists. The shader maps
// fragment centres back to font coordinates using the second record's zw.
pub(crate) fn batch(layout: &LineLayout, stamps: &[Stamp], w: f32, h: f32) -> Option<Vec<Edge>> {
    const MAX_RECORDS: usize = 8 * 1024 * 1024 / size_of::<Edge>();
    if stamps.is_empty() || stamps.len() > MAX_RECORDS / 2 {
        return None;
    }
    let mut data = vec![[0.; 4]; stamps.len() * 2 + 1];
    data[0] = [w, h, 0., 0.];
    let mut offsets = HashMap::new();
    for (i, stamp) in stamps.iter().enumerate() {
        let Glyph::Edges(path, phase) = &stamp.glyph else { return None };
        let placement = layout.slots[stamp.index].placement;
        let x = placement.tex.0 + stamp.left - placement.origin.0;
        let y = placement.tex.1 + stamp.top - placement.origin.1 + stamp.strip as f32 * placement.weight_stride;
        let p = path.placement(*phase);
        let offset = *offsets.entry(Rc::as_ptr(path)).or_insert_with(|| {
            let offset = data.len();
            data.extend_from_slice(&path.edges);
            offset
        });
        if data.len() > MAX_RECORDS {
            return None;
        }
        // Channel 3 writes the same mask to RGB.
        let channel = if stamp.variable { stamp.channel } else { 3 };
        data[i * 2 + 1] = [x, y, p.width as f32, p.height as f32];
        data[i * 2 + 2] = [offset as f32, channel as f32, p.left as f32 - *phase as f32 * 0.25, p.top as f32];
    }
    Some(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_cover_each_intersected_row_once_in_either_direction() {
        let top = [1., 9., 2., 5.];
        let bottom = [2., 0., 1., 5.];
        let long = [4., 8.5, 6., 0.25];
        let data = bands(&[top, bottom, long], 9., 9).unwrap();
        for (row, expected) in [[long, top], [long, bottom], [long, bottom]].iter().enumerate() {
            let [start, len, ..] = data[row];
            assert_eq!(&data[start as usize..(start + len) as usize], expected);
        }
    }

    #[test]
    fn oversized_band_tables_fall_back_before_upload() {
        assert!(bands(&[[1., 1024., 2., 0.]; 33], 1024., 1024).is_none());
    }

    #[test]
    #[ignore = "set BRACCATO_TEST_FONTS to a path list starting with a Latin font"]
    fn outline_bounds_match_cpu_masks_at_all_subpixel_phases() {
        let paths = std::env::var_os("BRACCATO_TEST_FONTS").unwrap();
        let mut data = std::fs::read(std::env::split_paths(&paths).next().unwrap()).unwrap();
        if data.starts_with(b"wOF2") {
            data = crate::layout::native::decode_web_font(&data).unwrap();
        }
        let font = FontRef::from_index(&data, 0).unwrap();
        let mut masks = Masks::default();
        for c in ['A', 'g', 'í', 'o', 'W'] {
            let glyph = font.charmap().map(c);
            assert_ne!(glyph, 0);
            let key = |phase| Key { phase, font: [0, 0], size: 32.5_f32.to_bits(), coords: Vec::new(), glyph };
            let path = masks.path(font, key(0)).unwrap();
            for phase in 0..4 {
                assert!(Rc::ptr_eq(&path, &masks.path(font, key(phase)).unwrap()));
                let a = path.placement(phase);
                let b = masks.image(font, key(phase)).placement;
                assert_eq!((a.left, a.top, a.width, a.height), (b.left, b.top, b.width, b.height), "{c} phase {phase}");
            }
        }
    }
}
