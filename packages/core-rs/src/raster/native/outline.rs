//! Glyph outlines as `glyphs.wgsl` draws them, cut into the rows of their masks.
//! A simple TrueType glyph with one axis only has its points scaled here,
//! whatever its weight.
use super::Key;
use foldhash::HashMap;
use skrifa::{
    instance::{LocationRef, NormalizedCoord, Size},
    outline::OutlinePen,
    OutlineGlyphCollection,
};
use std::{
    collections::hash_map::Entry,
    hash::{BuildHasher, Hasher},
    ops::Range,
};
use swash::{
    zeno::{Placement, Point},
    FontRef,
};
mod rows;
mod variable;
use rows::{Points, Rows};

/// Four words of what `glyphs.wgsl` reads.
type Record = [u32; 4];

/// One glyph's mask among those of its batch.
#[derive(Clone, Debug)]
pub(super) struct Outline {
    /// Where it starts among the records of the batch.
    pub(super) records: u32,
    /// How the shader reads them: what `Geometry` adds to the channel.
    pub(super) info: u32,
    pub(super) placement: Placement,
    /// Identifies the shape and its phase.
    pub(super) stamp: u64,
}

/// The box around an outline, or its control points: the exact left and right
/// ends in pixels, and the rows it spans above the baseline.
#[derive(Clone, Copy, Debug)]
struct Bounds {
    left: f32,
    right: f32,
    bottom: i32,
    top: i32,
}

impl Bounds {
    /// None if the mask is too large for the records.
    fn new(min: Point, max: Point) -> Option<Self> {
        let bounds = Self { left: min.x, right: max.x, bottom: min.y.floor() as i32, top: max.y.ceil() as i32 };
        // One word holds two positions.
        let fits = |side: i32| (0..1024).contains(&side);
        (fits(bounds.width() as i32) && fits(bounds.top - bounds.bottom)).then_some(bounds)
    }

    /// The left edge which the records count from.
    fn origin(&self) -> f32 {
        self.left.floor()
    }

    /// Enough pixels for every phase.
    fn width(&self) -> u32 {
        ((self.right + 0.75).ceil() - self.origin()) as u32
    }

    fn height(&self) -> u32 {
        (self.top - self.bottom) as u32
    }

    /// The mask of one phase, and how many quarters of a pixel its left edge
    /// is to the right of the origin.
    fn place(&self, phase: u8) -> (Placement, i32) {
        let dx = f32::from(phase) * 0.25;
        let (left, right) = ((self.left + dx).floor(), (self.right + dx).ceil());
        let placement =
            Placement { left: left as i32, top: self.top, width: (right - left) as u32, height: self.height() };
        (placement, 4 * (left - self.origin()) as i32 - i32::from(phase))
    }
}

#[derive(Default)]
pub(super) struct Outlines {
    /// The records of every shape since the last start over. A weight on its
    /// way somewhere else often meets one that another letter had.
    pub(super) records: Vec<Record>,
    shapes: HashMap<u64, Shape>,
    /// Which shape a glyph has. Animated ones rarely come back exactly.
    glyphs: HashMap<Key, u64>,
    /// Counts the batches.
    batch: u32,
    /// The records of the current batch, and how many they are.
    pub(super) parts: Vec<Range<u32>>,
    len: u32,
    points: Points,
    rows: Rows<64>,
    templates: variable::Templates,
    pen: Pen,
    coords: Vec<NormalizedCoord>,
}

struct Shape {
    records: Range<u32>,
    bounds: Bounds,
    /// The last batch which has it, and where it starts there.
    batch: u32,
    at: u32,
}

impl Outlines {
    const GLYPHS: usize = 8192;
    /// Room for some thousand letters, and for one long line past the limit.
    const CAPACITY: usize = 8 * 1024 * 1024 / size_of::<Record>();
    const LIMIT: usize = Self::CAPACITY / 8 * 7;

    /// Starts a new batch.
    pub(super) fn clear(&mut self) {
        if self.records.len() > Self::LIMIT || self.glyphs.len() > Self::GLYPHS {
            self.records.clear();
            self.records.shrink_to(Self::CAPACITY);
            self.shapes.clear();
            self.glyphs.clear();
        }
        // Growing would copy megabytes in the middle of an animation.
        self.records.reserve_exact(Self::CAPACITY.saturating_sub(self.records.len()));
        self.batch = self.batch.wrapping_add(1);
        self.parts.clear();
        self.len = 0;
    }

    /// Adds the glyph's mask at a horizontal phase to the batch.
    pub(super) fn draw<'a>(
        &mut self,
        font: FontRef<'a>,
        key: &Key,
        phase: u8,
        collection: &mut Option<OutlineGlyphCollection<'a>>,
        animating: bool,
    ) -> Option<Outline> {
        let known = if animating { None } else { self.glyphs.get(key).copied() };
        let id = match known {
            Some(id) => id,
            None => {
                let id = self.shape(font, key, collection)?;
                if !animating {
                    self.glyphs.insert(key.clone(), id);
                }
                id
            }
        };
        let shape = self.shapes.get_mut(&id)?;
        if shape.batch != self.batch {
            (shape.batch, shape.at) = (self.batch, self.len);
            self.len += shape.records.len() as u32;
            self.parts.push(shape.records.clone());
        }
        let (placement, shift) = shape.bounds.place(phase);
        let info = rows::bits(shape.bounds.width()) << 8 | ((shift + 3) as u32) << 16;
        // Zero marks a cell with more than one glyph, or none.
        let stamp = id << 3 | 4 | u64::from(phase);
        Some(Outline { records: shape.at, info, placement, stamp })
    }

    /// Finds the glyph's shape, or cuts it into rows.
    fn shape<'a>(
        &mut self,
        font: FontRef<'a>,
        key: &Key,
        collection: &mut Option<OutlineGlyphCollection<'a>>,
    ) -> Option<u64> {
        let template = self.templates.scale(font.data, key);
        let (bounds, points) = match template {
            Some(scaled) => scaled,
            None => self.scale(font, key, collection)?,
        };
        // Points alone do not tell which of them are on the curve.
        let id = foldhash::fast::FixedState::default().hash_one((key.font, key.glyph, points));
        if let Entry::Vacant(entry) = self.shapes.entry(id) {
            match template {
                Some(_) => self.templates.flatten(key, &bounds, &mut self.points)?,
                None => self.pen.path.flatten(&bounds, &mut self.points),
            }
            let size = (bounds.width(), bounds.height());
            let start = self.records.len() as u32;
            self.rows.trace(&self.points, size, &mut self.records).or_else(|| {
                // Dozens of strokes side by side are rare enough to start over.
                Rows::<1024>::default().trace(&self.points, size, &mut self.records)
            })?;
            let records = start..self.records.len() as u32;
            entry.insert(Shape { records, bounds, batch: self.batch.wrapping_sub(1), at: 0 });
        }
        Some(id)
    }

    /// Asks the font scaler, for composites, other formats and other axes.
    fn scale<'a>(
        &mut self,
        font: FontRef<'a>,
        key: &Key,
        collection: &mut Option<OutlineGlyphCollection<'a>>,
    ) -> Option<(Bounds, u64)> {
        // Resolve font tables once per run, for its first such glyph.
        let collection = match collection {
            Some(collection) => collection,
            None => collection
                .insert(OutlineGlyphCollection::new(&skrifa::FontRef::from_index(font.data, key.font[1] as u32).ok()?)),
        };
        self.coords.clear();
        self.coords.extend(key.coords.iter().copied().map(NormalizedCoord::from_bits));
        let size = Size::new(f32::from_bits(key.size));
        self.pen.reset();
        collection
            .get(skrifa::GlyphId::from(key.glyph))?
            .draw((size, LocationRef::new(&self.coords)), &mut self.pen)
            .ok()?;
        self.pen.close();
        self.pen.path.bounds()
    }
}

/// A flattened outline in pixels, relative to its origin on the baseline.
/// Its bounds include the control points.
#[derive(Default)]
struct Path {
    points: Vec<Point>,
    starts: Vec<usize>,
    min: Point,
    max: Point,
}

impl Path {
    /// The box around it, and a hash of its points.
    fn bounds(&self) -> Option<(Bounds, u64)> {
        // Some non-whitespace clusters include an empty outline, e.g. a
        // zero-width formatting glyph. Keep it on the same path as its run.
        let (min, max) = if self.points.is_empty() { Default::default() } else { (self.min, self.max) };
        let mut hasher = foldhash::fast::FixedState::default().build_hasher();
        for p in &self.points {
            hasher.write_u64(u64::from(p.x.to_bits()) << 32 | u64::from(p.y.to_bits()));
        }
        Some((Bounds::new(min, max)?, hasher.finish()))
    }

    fn flatten(&self, bounds: &Bounds, points: &mut Points) {
        let (left, top) = (bounds.origin(), bounds.top as f32);
        points.clear();
        // Never negative, so this rounds to the nearest step.
        let step = |p: Point| [p.x - left, top - p.y].map(|v| (v * rows::ONE as f32 + 0.5) as i32);
        let ends = self.starts.iter().skip(1).copied().chain([self.points.len()]);
        for (&start, end) in self.starts.iter().zip(ends) {
            points.start(step(self.points[start]));
            self.points[start + 1..end].iter().for_each(|&point| points.line(step(point)));
        }
    }
}

/// Flattens an unhinted Skrifa outline, retaining only its scratch allocation.
#[derive(Default)]
struct Pen {
    path: Path,
    start: Point,
    from: Point,
    open: bool,
}

impl Pen {
    fn reset(&mut self) {
        self.path.points.clear();
        self.path.starts.clear();
        self.path.min = Point::new(f32::MAX, f32::MAX);
        self.path.max = Point::new(f32::MIN, f32::MIN);
        self.open = false;
    }

    fn point(&mut self, x: f32, y: f32) -> Point {
        let Path { min, max, .. } = &mut self.path;
        *min = Point::new(min.x.min(x), min.y.min(y));
        *max = Point::new(max.x.max(x), max.y.max(y));
        Point::new(x, y)
    }

    fn line(&mut self, to: Point) {
        self.path.points.push(to);
        self.from = to;
    }
}

// The maximum deviation from each chord is bounded by max |P''| / (8 n²).
fn steps(curvature: f32) -> usize {
    (curvature / (8. * 0.05)).sqrt().ceil().clamp(1., Points::LINES as f32) as usize
}

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.close();
        self.start = self.point(x, y);
        self.path.starts.push(self.path.points.len());
        self.line(self.start);
        self.open = true;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let to = self.point(x, y);
        self.line(to);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let origin = self.from;
        let c = self.point(cx, cy);
        let p = self.point(x, y);
        let n = steps(2. * (origin - c * 2. + p).length());
        for i in 1..n {
            let t = i as f32 / n as f32;
            let s = 1. - t;
            self.line(origin * (s * s) + c * (2. * s * t) + p * (t * t));
        }
        self.line(p);
    }
    fn curve_to(&mut self, cx: f32, cy: f32, dx: f32, dy: f32, x: f32, y: f32) {
        let origin = self.from;
        let c = self.point(cx, cy);
        let d = self.point(dx, dy);
        let p = self.point(x, y);
        let n = steps(6. * (origin - c * 2. + d).length().max((c - d * 2. + p).length()));
        for i in 1..n {
            let t = i as f32 / n as f32;
            let s = 1. - t;
            self.line(origin * (s * s * s) + c * (3. * s * s * t) + d * (3. * s * t * t) + p * (t * t * t));
        }
        self.line(p);
    }
    fn close(&mut self) {
        if self.open {
            self.line(self.start);
            self.open = false;
        }
    }
}

#[cfg(test)]
impl Outline {
    /// The mask the shader draws, given the records of the batch.
    pub(super) fn coverage(&self, records: &[Record]) -> Vec<u8> {
        let (bits, shift) = (self.info >> 8 & 255, (self.info >> 16) as f32 * 0.25 - 0.75);
        rows::coverage(&records[self.records as usize..], bits, shift, (self.placement.width, self.placement.height))
    }
}

#[cfg(test)]
impl Outlines {
    /// The records of the batch.
    pub(super) fn batch(&self) -> Vec<Record> {
        self.parts.iter().flat_map(|part| &self.records[part.start as usize..part.end as usize]).copied().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_outlines_leave_the_line_to_the_cpu() {
        let mut pen = Pen::default();
        let mut draw = |width: f32, height: f32| {
            pen.reset();
            pen.move_to(0., 0.);
            pen.line_to(width, height);
            pen.line_to(width, 0.);
            pen.close();
            let (mut points, mut records) = (Points::default(), Vec::new());
            let (bounds, _) = pen.path.bounds()?;
            pen.path.flatten(&bounds, &mut points);
            let size = (bounds.width(), bounds.height());
            Rows::<64>::default().trace(&points, size, &mut records)?;
            Some((rows::coverage(&records, rows::bits(size.0), 0., (width as u32, size.1)), size))
        };
        for (width, height) in [(1023., 1.), (1., 1024.)] {
            assert!(draw(width, height).is_none());
        }
        let (mask, size) = draw(1022., 1022.).unwrap();
        assert_eq!(size, (1023, 1022));
        // Half of every pixel on the diagonal, and all of those below it.
        for (at, cover) in mask.iter().enumerate() {
            let want = match (at % 1022 + at / 1022).cmp(&1021) {
                std::cmp::Ordering::Less => 0u8,
                std::cmp::Ordering::Equal => 128,
                std::cmp::Ordering::Greater => 255,
            };
            assert!(cover.abs_diff(want) <= 1, "{cover} for {want} at {at}");
        }
        // An outline without points has no pixels, but is no failure.
        pen.reset();
        let (bounds, _) = pen.path.bounds().unwrap();
        for phase in 0..4 {
            let (p, _) = bounds.place(phase);
            assert_eq!(p.height, 0);
        }
        let (mut points, mut records) = (Points::default(), Vec::new());
        pen.path.flatten(&bounds, &mut points);
        Rows::<64>::default().trace(&points, (bounds.width(), 0), &mut records).unwrap();
        assert_eq!(records, vec![[0; 4]]);
    }

    #[test]
    fn phases_share_records_which_start_over_when_full() {
        let data = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts/noto-sans-latin-wght-normal.woff2"),
        )
        .unwrap();
        let data = crate::layout::native::decode_web_font(&data).unwrap();
        let font = FontRef::from_index(&data, 0).unwrap();
        let mut outlines = Outlines::default();
        let draw = |outlines: &mut Outlines, phase, weight, animating| {
            let glyph = font.charmap().map('o');
            let key = Key { size: 40f32.to_bits(), coords: smallvec::smallvec![weight], glyph, ..Key::default() };
            outlines.draw(font, &key, phase, &mut None, animating).unwrap()
        };
        outlines.clear();
        let first = draw(&mut outlines, 0, 1000, true);
        let one = outlines.records.len();
        let mut masks = Vec::new();
        for phase in 0..4 {
            let outline = draw(&mut outlines, phase, 1000, phase > 1);
            assert_eq!((outline.records, outlines.records.len()), (0, one));
            let sum: u32 = outline.coverage(&outlines.batch()).iter().map(|&v| u32::from(v)).sum();
            masks.push((outline.placement.left, sum));
        }
        // Only the pixels' own rounding tells their areas apart.
        assert!(
            masks.iter().all(|mask| mask.0 >= first.placement.left && mask.1.abs_diff(masks[0].1) < 200),
            "{masks:?}"
        );
        let other = draw(&mut outlines, 0, 2000, true);
        assert_eq!((other.records as usize, outlines.parts.len()), (one, 2));
        // The next line finds both, wherever they are.
        outlines.clear();
        let again = draw(&mut outlines, 0, 2000, true);
        assert_eq!((again.records, again.stamp, outlines.parts.len()), (0, other.stamp, 1));
        assert_eq!(again.coverage(&outlines.batch()), other.coverage(&outlines.records));
        // Only a new line starts over, once little room is left.
        outlines.records.resize(Outlines::LIMIT + 1, [0; 4]);
        assert_eq!(draw(&mut outlines, 0, 2000, true).records, 0);
        outlines.clear();
        assert!(outlines.records.is_empty() && outlines.records.capacity() >= Outlines::CAPACITY);
        assert_eq!(draw(&mut outlines, 1, 2000, false).stamp, other.stamp + 1);
    }

    #[test]
    fn cached_variations_match_font_scaler() {
        let paths = std::env::var_os("BRACCATO_TEST_FONTS").unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("fonts/noto-sans-latin-wght-normal.woff2")
                .into_os_string()
        });
        let mut tested = 0;
        for path in std::env::split_paths(&paths) {
            let mut data = std::fs::read(&path).unwrap();
            if data.starts_with(b"wOF2") {
                data = crate::layout::native::decode_web_font(&data).unwrap();
            }
            let f = FontRef::from_index(&data, 0).unwrap();
            let Some(axis) = f.variations().find_by_tag(swash::tag_from_bytes(b"wght")) else { continue };
            if f.variations().len() != 1 {
                continue;
            }
            let mut fresh = None;
            let (mut points, mut rows) = (Points::default(), Rows::<64>::default());
            let mut templates = variable::Templates::default();
            let mut scaler = Outlines::default();
            for glyph in 0..f.metrics(&[]).glyph_count {
                // Includes the default weight, which the scaler rounds differently.
                let weights = [100f32, 245.45, 312.50, 400., 411.234, 512.73, 638.7856, 763.66, 826.888, 900.];
                for case in (glyph as usize % 7..30).step_by(7) {
                    let (size, weight) = ([27.25f32, 51.382, 111.425][case % 3], weights[case % 10]);
                    let coords = smallvec::smallvec![axis.normalize(weight)];
                    let key = Key { phase: 0, font: [0, 0], size: size.to_bits(), coords, glyph };
                    let Some((bounds, _)) = templates.scale(&data, &key) else { continue };
                    let (want, _) = scaler.scale(f, &key, &mut fresh).unwrap();
                    let name = format!("glyph {glyph} at {size} {weight}");
                    assert_eq!(format!("{bounds:?}"), format!("{want:?}"), "{name}");
                    templates.flatten(&key, &bounds, &mut points).unwrap();
                    scaler.pen.path.flatten(&bounds, &mut scaler.points);
                    let (size, shift) = ((bounds.width(), bounds.height()), f32::from(glyph % 4) * -0.25);
                    let [got, want] = [&points, &scaler.points].map(|points| {
                        let mut records = Vec::new();
                        rows.trace(points, size, &mut records).unwrap();
                        rows::coverage(&records, rows::bits(size.0), shift, size)
                    });
                    let worst = got.iter().zip(&want).map(|(a, b)| a.abs_diff(*b)).max();
                    assert!(worst <= Some(1), "{name} differs by {worst:?}");
                    tested += 1;
                }
            }
        }
        assert!(tested > 0);
    }
}
