//! Simple TrueType glyphs can reuse their decoded contour points and variation tuples.
//! Scale in exactly the same order as Skrifa's unhinted FreeType path, including
//! rounding the design-space deltas to F26.6 before applying the size.
use super::{Key, Pen};
use foldhash::HashMap;
use skrifa::{
    raw::{
        tables::glyf::{
            outline::{outline_to_path, PathContourStart},
            Glyph, PointFlags,
        },
        types::{F26Dot6, Fixed, Point},
        TableProvider,
    },
    GlyphId,
};

#[derive(Default)]
pub(crate) struct Templates {
    glyphs: HashMap<([u64; 2], u16), Option<Template>>,
    scaled: Vec<Point<F26Dot6>>,
    scratch: Vec<Point<i32>>,
}

pub(super) struct Scaled<'a> {
    glyph: &'a Template,
    points: &'a [Point<F26Dot6>],
}

impl Scaled<'_> {
    pub(super) fn bytes(&self) -> &[u8] {
        bytemuck::cast_slice(self.points)
    }

    pub(super) fn draw(&self, pen: &mut Pen) -> bool {
        outline_to_path(self.points, &self.glyph.flags, &self.glyph.contours, PathContourStart::default(), pen)
    }
}

impl Templates {
    pub(super) fn scale(&mut self, font: &[u8], key: &Key) -> Option<Scaled<'_>> {
        let &[coord] = key.coords.as_slice() else { return None };
        // Keep a bounded number of both decoded glyphs and unsupported outlines.
        if self.glyphs.len() >= 512 {
            self.glyphs.clear();
        }
        let glyph = self.glyphs.entry((key.font, key.glyph)).or_insert_with(|| Template::read(font, key)).as_ref()?;
        glyph
            .scale(coord, f32::from_bits(key.size), &mut self.scaled, &mut self.scratch)
            .then_some(Scaled { glyph, points: &self.scaled })
    }
}

struct Template {
    units: i32,
    points: Vec<Point<i32>>,
    contours: Vec<u16>,
    flags: Vec<PointFlags>,
    regions: Vec<Region>,
}

struct Region {
    start: i32,
    peak: i32,
    end: i32,
    deltas: Vec<Point<i32>>,
    interpolate: Vec<Between>,
}

struct Between {
    // Simple outlines here have at most 192 points. The two endpoints
    // and deltas are checked below before storing their differences.
    index: u8,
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
            || count > 192
            || simple.end_pts_of_contours().len() > count
            || gvar.axis_count() != 1
            || font.hmtx().ok()?.side_bearing(id)? != simple.x_min()
        {
            return None;
        }
        let contours: Vec<_> = simple.end_pts_of_contours().iter().map(|v| v.get()).collect();
        if contours.windows(2).any(|ends| ends[1] <= ends[0]) {
            return None;
        }
        let mut points = vec![Point::new(0i32, 0); count];
        let mut flags = vec![PointFlags::default(); count];
        simple.read_points_fast(&mut points, &mut flags).ok()?;
        // Leave composites and phantom point
        // adjustments to the font scaler. A changing left phantom point
        // would also move the origin of the drawn outline.
        let mut regions = Vec::new();
        for tuple in gvar.glyph_variation_data(id).ok()??.tuples() {
            if regions.len() >= 4 {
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
            let mut interpolate = Vec::new();
            let mut deltas = vec![Point::new(0, 0); count];
            let mut assigned = vec![false; count];
            let mut prev = None;
            for d in tuple.deltas() {
                let i = d.position as usize;
                if prev.is_some_and(|p| p >= i) || i >= count + 4 {
                    return None;
                }
                prev = Some(i);
                if i < count {
                    deltas[i] = Point::new(d.x_delta, d.y_delta);
                    assigned[i] = true;
                } else if i == count && d.x_delta != 0 {
                    return None;
                }
            }
            if !tuple.has_deltas_for_all_points() {
                fill(&points, &contours, &mut deltas, &assigned, &mut interpolate)?;
            } else if prev != Some(count + 3) || !assigned.iter().all(|b| *b) {
                return None;
            }
            regions.push(Region { start, end, peak, deltas, interpolate });
        }
        if regions.is_empty() {
            return None;
        }
        Some(Self { units, points, flags, contours, regions })
    }

    fn scale(&self, coord: i16, size: f32, scaled: &mut Vec<Point<F26Dot6>>, scratch: &mut Vec<Point<i32>>) -> bool {
        let scale = Fixed::from_bits((size * 64.) as i32) / Fixed::from_bits(self.units);
        let mut active = self.regions.iter().filter_map(|r| {
            let s = r.scalar(i32::from(coord));
            (s != 0).then_some((s, r))
        });
        let Some((a, first)) = active.next() else { return false };
        let second = active.next();
        if active.next().is_some() {
            return false;
        }
        let apply = |p: i32, delta: i32| {
            let value = F26Dot6::from_i32(p) + Fixed::from_bits(delta).to_f26dot6();
            // This scale includes a factor of 64. Round it back out only
            // after the Fixed multiply, just like the unhinted scaler.
            let scaled = Fixed::from_bits(value.to_bits()) * scale;
            F26Dot6::from_bits(F26Dot6::from_bits(scaled.to_bits()).to_i32())
        };
        scaled.clear();
        let map = |p: &Point<i32>, x: i32, y: i32| Point::new(apply(p.x, x), apply(p.y, y));
        if first.interpolate.is_empty() && second.is_none_or(|(_, r)| r.interpolate.is_empty()) {
            if let Some((b, last)) = second {
                scaled.extend(self.points.iter().zip(&first.deltas).zip(&last.deltas).map(|((p, x), y)| {
                    let add = |x: i32, y: i32| x.wrapping_mul(a).wrapping_add(y.wrapping_mul(b));
                    map(p, add(x.x, y.x), add(x.y, y.y))
                }));
            } else {
                scaled.extend(
                    self.points
                        .iter()
                        .zip(&first.deltas)
                        .map(|(p, x)| map(p, x.x.wrapping_mul(a), x.y.wrapping_mul(a))),
                );
            }
        } else {
            scratch.clear();
            scratch.extend(first.deltas.iter().map(|d| d.map(|v| v.wrapping_mul(a))));
            first.adjust(scratch, a);
            if let Some((b, last)) = second {
                for (d, x) in scratch.iter_mut().zip(&last.deltas) {
                    d.x = d.x.wrapping_add(x.x.wrapping_mul(b));
                    d.y = d.y.wrapping_add(x.y.wrapping_mul(b));
                }
                last.adjust(scratch, b);
            }
            scaled.extend(self.points.iter().zip(scratch).map(|(p, d)| map(p, d.x, d.y)));
        }
        true
    }
}

// A sparse point outside its two references' coordinate range inherits
// the nearer delta. Equal deltas are constant through the whole span.
// Only the points strictly between two different displacements still
// need a division at the requested weight, with the scaler's rounding.
fn fill(
    points: &[Point<i32>],
    contours: &[u16],
    deltas: &mut [Point<i32>],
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
                    if dx == dy {
                        Some(dx)
                    } else if x == y {
                        Some(0)
                    } else if v <= x.min(y) {
                        Some(if x < y { dx } else { dy })
                    } else if v >= x.max(y) {
                        Some(if x < y { dy } else { dx })
                    } else {
                        // Keep these spans in the representable 16.16 range.
                        if [x, y, dx, dy].iter().any(|v| v.unsigned_abs() >= 8192) {
                            return None;
                        }
                        let (lo, hi, d1, d2) = if x < y { (x, y, dx, dy) } else { (y, x, dy, dx) };
                        interpolate.push(Between {
                            index: i as u8,
                            vertical,
                            span: (hi - lo) as i16,
                            distance: (v - lo) as i16,
                            difference: (d2 - d1) as i16,
                        });
                        Some(d1)
                    }
                };
                deltas[i] = Point::new(
                    inherit(p.x, left.x, right.x, d.x, e.x, false)?,
                    inherit(p.y, left.y, right.y, d.y, e.y, true)?,
                );
            }
            a = b;
        }
    }
    Some(())
}

impl Region {
    fn adjust(&self, deltas: &mut [Point<i32>], scalar: i32) {
        for i in &self.interpolate {
            let span = Fixed::from_i32(i32::from(i.span));
            let scale = (span + Fixed::from_bits(i32::from(i.difference) * scalar)) / span;
            let adjustment = (scale.to_bits() - 65536) * i32::from(i.distance);
            let d = &mut deltas[usize::from(i.index)];
            let v = if i.vertical { &mut d.y } else { &mut d.x };
            *v = v.wrapping_add(adjustment);
        }
    }
}
