//! Simple TrueType glyphs can reuse their decoded contour points and variation tuples.
//! Scale in exactly the same order as Skrifa's unhinted FreeType path, including
//! rounding the design-space deltas to F26.6 before applying the size.
use super::{Bounds, Key, Points};
use foldhash::HashMap;
use skrifa::{
    raw::{
        tables::glyf::{Glyph, PointFlags, PointMarker},
        types::{Fixed, Point as Raw},
        TableProvider,
    },
    GlyphId,
};
use std::hash::BuildHasher;
use swash::zeno::Point;
use wide::{f32x4, i32x4};

#[derive(Default)]
pub(super) struct Templates {
    glyphs: HashMap<([u64; 2], u16), Option<Template>>,
    scaled: Vec<[i32; 2]>,
    scratch: Vec<[i32; 2]>,
}

impl Templates {
    /// Scales the glyph. Returns the box around it and a hash of its points.
    pub(super) fn scale(&mut self, font: &[u8], key: &Key) -> Option<(Bounds, u64)> {
        let &[coord] = key.coords.as_slice() else { return None };
        // Keep a bounded number of both decoded glyphs and unsupported outlines.
        if self.glyphs.len() >= 512 {
            self.glyphs.clear();
        }
        let glyph = self.glyphs.entry((key.font, key.glyph)).or_insert_with(|| Template::read(font, key)).as_ref()?;
        glyph.scale(coord, f32::from_bits(key.size), &mut self.scaled, &mut self.scratch);
        let hash = foldhash::fast::FixedState::default().hash_one(self.scaled.as_flattened());
        Some((bounds(&self.scaled)?, hash))
    }

    /// Flattens the glyph, which has to be the one scaled last.
    pub(super) fn flatten(&self, key: &Key, bounds: &Bounds, points: &mut Points) -> Option<()> {
        let glyph = self.glyphs.get(&(key.font, key.glyph))?.as_ref()?;
        glyph.flatten(&self.scaled, bounds.origin() as i32 * 64, bounds.top * 64, points);
        Some(())
    }
}

struct Template {
    units: i32,
    points: Vec<[i32; 2]>,
    curves: Vec<Curve>,
    regions: Vec<Region>,
}

/// Which points one curve runs through.
struct Curve {
    from: u16,
    control: u16,
    to: u16,
    /// Whether it starts a contour, is a straight line, or a curve starting
    /// or ending halfway to its neighbour's control point.
    shape: u16,
}

impl Curve {
    const STRAIGHT: u16 = 4;
    const FROM_MIDDLE: u16 = 1;
    const TO_MIDDLE: u16 = 2;
    const FIRST: u16 = 8;
}

struct Region {
    start: i32,
    peak: i32,
    end: i32,
    deltas: Vec<[i32; 2]>,
    interpolate: Vec<Between>,
}

struct Between {
    index: u16,
    vertical: bool,
    span: i16,
    distance: i16,
    difference: i16,
}

impl Region {
    // One axis, one side of zero. Return a 16.16 support scalar.
    fn scalar(&self, value: i32) -> i32 {
        if value == self.peak {
            return 65536;
        }
        if value <= self.start || value >= self.end {
            return 0;
        }
        let (x, d) = if value < self.peak {
            (value - self.start, self.peak - self.start)
        } else {
            (self.end - value, self.end - self.peak)
        };
        (x * 65536 + d / 2) / d
    }

    // Points strictly between two different displacements still need a
    // division at the requested weight, with the scaler's rounding.
    fn adjust(&self, deltas: &mut [[i32; 2]], scalar: i32) {
        for i in &self.interpolate {
            let span = Fixed::from_i32(i32::from(i.span));
            let scale = (span + Fixed::from_bits(i32::from(i.difference) * scalar)) / span;
            let adjustment = (scale.to_bits() - 65536) * i32::from(i.distance);
            let v = &mut deltas[usize::from(i.index)][usize::from(i.vertical)];
            *v = v.wrapping_add(adjustment);
        }
    }
}

impl Template {
    fn read(data: &[u8], key: &Key) -> Option<Self> {
        let id = GlyphId::from(key.glyph);
        let font = skrifa::FontRef::from_index(data, key.font[1] as u32).ok()?;
        if skrifa::OutlineGlyphCollection::new(&font).format() != Some(skrifa::outline::OutlineGlyphFormat::Glyf) {
            return None;
        }
        let glyph = font.loca(None).ok()?.get(id, &font.glyf().ok()?)?.into_glyph()?;
        let Glyph::Simple(simple) = glyph else { return None };
        let count = simple.num_points();
        let gvar = font.gvar().ok()?;
        let units = font.head().ok()?.units_per_em() as i32;
        if !(16..=16384).contains(&units)
            || count == 0
            || count > 2048
            || simple.end_pts_of_contours().len() > count
            || gvar.axis_count() != 1
            || font.hmtx().ok()?.side_bearing(id)? != simple.x_min()
        {
            return None;
        }
        let contours: Vec<_> = simple.end_pts_of_contours().iter().map(|v| v.get()).collect();
        if contours.windows(2).any(|ends| ends[1] <= ends[0])
            || contours.last().map(|&end| end as usize + 1) != Some(count)
        {
            return None;
        }
        let mut points = vec![Raw::new(0i32, 0); count];
        let mut flags = vec![PointFlags::default(); count];
        simple.read_points_fast(&mut points, &mut flags).ok()?;
        let curves = curves(&contours, &flags)?;
        // Leave composites and phantom point
        // adjustments to the font scaler. A changing left phantom point
        // would also move the origin of the drawn outline.
        let mut regions = Vec::new();
        for tuple in gvar.glyph_variation_data(id).ok()??.tuples() {
            if regions.len() >= 8 {
                return None;
            }
            let peak = i32::from(tuple.peak().get(0)?.to_bits());
            let start =
                tuple.intermediate_start().map_or(peak.min(0), |v| i32::from(v.get(0).unwrap_or_default().to_bits()));
            let end =
                tuple.intermediate_end().map_or(peak.max(0), |v| i32::from(v.get(0).unwrap_or_default().to_bits()));
            if peak == 0 || start < -16384 || end > 16384 || start > peak || peak > end || (start < 0 && end > 0) {
                return None;
            }
            // Four phantom points follow those of the outline.
            let mut all = vec![Raw::new(0i32, 0); count + 4];
            let mut marks = vec![PointFlags::default(); count + 4];
            let sparse = !tuple.has_deltas_for_all_points();
            if sparse {
                tuple.accumulate_sparse_deltas(&mut all, &mut marks, Fixed::ONE).ok()?;
            } else {
                tuple.accumulate_dense_deltas(&mut all, Fixed::ONE).ok()?;
            }
            // The scaler keeps the lower half of larger ones.
            if all[count].x != 0 || all.iter().any(|d| [d.x, d.y].iter().any(|&v| i16::try_from(v).is_err())) {
                return None;
            }
            let mut deltas: Vec<_> = all[..count].iter().map(|d| [d.x, d.y]).collect();
            let mut interpolate = Vec::new();
            if sparse {
                let assigned: Vec<_> = marks.iter().map(|mark| mark.has_marker(PointMarker::HAS_DELTA)).collect();
                fill(&points, &contours, &mut deltas, &assigned, &mut interpolate)?;
            }
            regions.push(Region { start, end, peak, deltas, interpolate });
        }
        if regions.is_empty() {
            return None;
        }
        Some(Self { units, points: points.iter().map(|p| [p.x, p.y]).collect(), curves, regions })
    }

    /// The outline's points in 26.6 pixels.
    fn scale(&self, coord: i16, size: f32, scaled: &mut Vec<[i32; 2]>, deltas: &mut Vec<[i32; 2]>) {
        let scale = (Fixed::from_bits((size * 64.) as i32) / Fixed::from_bits(self.units)).to_bits();
        let mul = |a: i32| {
            let ab = i64::from(a) * i64::from(scale);
            ((ab + 0x8000 - i64::from(ab < 0)) >> 16) as i32
        };
        scaled.clear();
        if coord == 0 {
            scaled.extend(self.points.iter().map(|p| p.map(mul)));
            return;
        }
        deltas.clear();
        deltas.resize(self.points.len(), [0; 2]);
        for region in &self.regions {
            let scalar = region.scalar(i32::from(coord));
            if scalar == 0 {
                continue;
            }
            for (sum, d) in deltas.as_flattened_mut().iter_mut().zip(region.deltas.as_flattened()) {
                *sum = sum.wrapping_add(d.wrapping_mul(scalar));
            }
            region.adjust(deltas, scalar);
        }
        scaled.extend(self.points.iter().zip(&*deltas).map(|(p, d)| {
            // Round the delta to 26.6 font units. This scale includes a factor
            // of 64. Round it back out only after the multiply, just like the
            // unhinted scaler.
            [0, 1].map(|i| {
                let v = p[i].wrapping_mul(64).wrapping_add(d[i].wrapping_add(0x200) >> 10);
                mul(v).wrapping_add(32) >> 6
            })
        }));
    }

    /// Flattens the scaled outline, given where its mask starts.
    fn flatten(&self, scaled: &[[i32; 2]], left: i32, top: i32, points: &mut Points) {
        points.clear();
        // A point's coordinates, twice.
        let twice = |[x, y]: [i32; 2]| i32x4::from_array([x, y, x, y]);
        let once = |p: f32x4| bytemuck::cast::<_, [[f32; 2]; 2]>(p)[0];
        let (origin, scale) = (twice([left, top]), f32x4::from_array([1. / 64., -1. / 64., 1. / 64., -1. / 64.]));
        let pixels = |p: i32x4| f32x4::from_i32x4(p - origin) * scale;
        // Rounds towards zero.
        let middle = |a: i32x4, b: i32x4| {
            let sum = a + b;
            (sum - (sum >> 31)) >> 1
        };
        // Every curve starts where the one before it ends.
        let mut a = f32x4::ZERO;
        for curve in &self.curves {
            let [c, mut b] = [curve.control, curve.to].map(|i| twice(scaled[usize::from(i)]));
            if curve.shape & Curve::TO_MIDDLE != 0 {
                b = middle(c, b);
            }
            if curve.shape & Curve::FIRST != 0 {
                let mut from = twice(scaled[usize::from(curve.from)]);
                if curve.shape & Curve::FROM_MIDDLE != 0 {
                    from = middle(from, c);
                }
                a = pixels(from);
                points.start(once(a));
            }
            let b = pixels(b);
            if curve.shape & Curve::STRAIGHT != 0 {
                points.line(once(b));
            } else {
                let along = pixels(c) - a;
                let bend = b - a - (along + along);
                points.curve(a, along + along, bend, lines(bend), once(b));
            }
            a = b;
        }
    }
}

/// How many lines a curve needs, given its bend: as many as `super::steps`
/// gives, but most curves need no square root.
#[inline(always)]
fn lines(bend: f32x4) -> usize {
    // The bend at which n lines are not enough is 0.2 n² pixels long.
    const fn limit(n: f32) -> f32 {
        let bend = 0.2 * n * n;
        bend * bend
    }
    const LIMITS: [f32; 4] = [limit(1.), limit(2.), limit(3.), limit(4.)];
    let square = bend * bend;
    let square = square + square.shuffle_consts::<1, 0, 3, 2>();
    let over = square.simd_gt(f32x4::from_array(LIMITS)).to_bitmask();
    if over == 15 {
        return super::steps(2. * square.to_array()[0].sqrt());
    }
    1 + over.count_ones() as usize
}

/// The box around the given 26.6 points.
fn bounds(points: &[[i32; 2]]) -> Option<Bounds> {
    let (mut min, mut max) = ([i32::MAX; 2], [i32::MIN; 2]);
    for p in points {
        min = [min[0].min(p[0]), min[1].min(p[1])];
        max = [max[0].max(p[0]), max[1].max(p[1])];
    }
    // Every point has to stay in the box, so no float may round.
    if min.iter().chain(&max).any(|v| v.unsigned_abs() > 1 << 24) {
        return None;
    }
    let [min, max] = [min, max].map(|[x, y]| Point::new(x as f32 / 64., y as f32 / 64.));
    Bounds::new(min, max)
}

/// Every contour is a ring of points. Two controls in a row leave out the
/// point halfway between them.
fn curves(contours: &[u16], flags: &[PointFlags]) -> Option<Vec<Curve>> {
    if flags.iter().any(|f| f.is_off_curve_cubic()) {
        return None;
    }
    let mut curves = Vec::new();
    let mut start = 0;
    for &end in contours {
        let first = curves.len();
        for i in start..=end {
            let from = if i == start { end } else { i - 1 };
            let to = if i == end { start } else { i + 1 };
            let on = |i: u16| flags[usize::from(i)].is_on_curve();
            if !on(i) {
                let shape = if on(from) { 0 } else { Curve::FROM_MIDDLE } | if on(to) { 0 } else { Curve::TO_MIDDLE };
                curves.push(Curve { from, control: i, to, shape });
            } else if on(to) && i != to {
                curves.push(Curve { from: i, control: i, to, shape: Curve::STRAIGHT });
            }
        }
        if let Some(curve) = curves.get_mut(first) {
            curve.shape |= Curve::FIRST;
        }
        start = end + 1;
    }
    Some(curves)
}

// A sparse point outside its two references' coordinate range inherits
// the nearer delta. Equal deltas are constant through the whole span.
// Only the points strictly between two different displacements still
// need a division at the requested weight, with the scaler's rounding.
fn fill(
    points: &[Raw<i32>],
    contours: &[u16],
    deltas: &mut [[i32; 2]],
    assigned: &[bool],
    interpolate: &mut Vec<Between>,
) -> Option<()> {
    let mut start = 0;
    for &end in contours {
        let range = start..=usize::from(end);
        start = usize::from(end) + 1;
        let Some(first) = range.clone().find(|&i| assigned[i]) else { continue };
        let mut a = first;
        let wrap = || (first + 1..start).chain(*range.start()..=first);
        let mut gap = wrap();
        for b in wrap().filter(|&i| assigned[i]) {
            for i in gap.by_ref() {
                if i == b {
                    break;
                }
                let p = points[i];
                let (left, right) = (points[a], points[b]);
                let (d, e) = (deltas[a], deltas[b]);
                let mut inherit = |v: i32, x: i32, y: i32, dx: i32, dy: i32, vertical| {
                    let (lo, hi, d1, d2) = if x < y { (x, y, dx, dy) } else { (y, x, dy, dx) };
                    if dx == dy {
                        Some(dx)
                    } else if x == y {
                        Some(0)
                    } else if v <= lo {
                        Some(d1)
                    } else if v >= hi {
                        Some(d2)
                    } else {
                        // Keep these spans in the representable 16.16 range.
                        if [x, y, dx, dy].iter().any(|v| v.unsigned_abs() >= 8192) {
                            return None;
                        }
                        interpolate.push(Between {
                            index: i as u16,
                            vertical,
                            span: (hi - lo) as i16,
                            distance: (v - lo) as i16,
                            difference: (d2 - d1) as i16,
                        });
                        Some(d1)
                    }
                };
                deltas[i] = [
                    inherit(p.x, left.x, right.x, d[0], e[0], false)?,
                    inherit(p.y, left.y, right.y, d[1], e[1], true)?,
                ];
            }
            a = b;
        }
    }
    Some(())
}
