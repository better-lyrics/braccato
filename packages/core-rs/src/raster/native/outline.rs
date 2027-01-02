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

/// Keep a glyph contiguous without moving earlier outlines when the cache grows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Span {
    chunk: u32,
    start: u32,
    end: u32,
}

#[derive(Default, Clone)]
pub(in crate::raster) struct Records {
    chunks: Vec<Vec<Record>>,
    current: usize,
    pub(super) len: usize,
}

impl Records {
    const CHUNK: usize = 256 * 1024 / size_of::<Record>();

    fn allocate(&mut self, count: usize) -> Option<&mut Vec<Record>> {
        if self.len + count > Outlines::MOST {
            return None;
        }
        if self.chunks.get(self.current).is_some_and(|c| !c.is_empty() && c.len() + count > c.capacity()) {
            self.current += 1;
        }
        if self.current == self.chunks.len() {
            self.chunks.push(Vec::with_capacity(Self::CHUNK.max(count)));
        }
        Some(&mut self.chunks[self.current])
    }

    fn clear(&mut self) {
        // Reuse ordinary chunks on the next pass. A single exceptionally
        // large outline should not raise the cache's permanent footprint.
        self.chunks.retain(|c| c.capacity() == Self::CHUNK);
        self.chunks.truncate(Outlines::CAPACITY / Self::CHUNK);
        for chunk in &mut self.chunks {
            chunk.clear();
        }
        self.len = 0;
        self.current = 0;
    }

    pub(super) fn get(&self, span: Span) -> &[Record] {
        &self.chunks[span.chunk as usize][span.start as usize..span.end as usize]
    }
}

/// One glyph's mask.
#[derive(Clone, Debug)]
pub(super) struct Outline {
    /// Its shape among all records.
    pub(super) records: Span,
    /// How the shader reads them: what `Batch::glyphs` adds to the channel.
    pub(super) info: u32,
    pub(super) placement: Placement,
    /// Identifies the shape and, in the last two bits, its phase.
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
    pub(super) records: Records,
    shapes: HashMap<u64, Shape>,
    /// Which shape a glyph has. Animated ones rarely come back exactly.
    glyphs: HashMap<Key, u64>,
    points: Points,
    rows: Rows,
    templates: variable::Templates,
    pen: Pen,
    coords: Vec<NormalizedCoord>,
}

struct Shape {
    records: Span,
    bounds: Bounds,
}

impl Outlines {
    const GLYPHS: usize = 8192;
    /// How much to keep warm after a very long line. Ordinary songs only use a few chunks.
    const CAPACITY: usize = 8 * 1024 * 1024 / size_of::<Record>();
    const LIMIT: usize = Self::CAPACITY / 8 * 7;
    /// The CPU draws lines which need more. A texture of the usual 2048 rows
    /// holds as much.
    const MOST: usize = 4 * Self::CAPACITY;

    /// Starts a new line, which may drop the records of those before it.
    pub(super) fn clear(&mut self) {
        if self.records.len > Self::LIMIT || self.glyphs.len() > Self::GLYPHS {
            self.records.clear();
            self.shapes.clear();
            self.glyphs.clear();
        }
    }

    /// The glyph's mask at a horizontal phase.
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
        let shape = self.shapes.get(&id)?;
        let (placement, shift) = shape.bounds.place(phase);
        let info = rows::bits(shape.bounds.width()) << 8 | ((shift + 3) as u32) << 16;
        // Zero marks a cell with more than one glyph, or none.
        let stamp = id << 3 | 4 | u64::from(phase);
        Some(Outline { records: shape.records, info, placement, stamp })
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
            let records = self.rows.trace(&self.points, (bounds.width(), bounds.height()), &mut self.records)?;
            entry.insert(Shape { records, bounds });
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
        // Curves may leave their box by the last bit of a float.
        let place = |p: Point| [p.x - left, (top - p.y).clamp(0., bounds.height() as f32)];
        let ends = self.starts.iter().skip(1).copied().chain([self.points.len()]);
        for (&start, end) in self.starts.iter().zip(ends) {
            points.start(place(self.points[start]));
            self.points[start + 1..end].iter().for_each(|&point| points.line(place(point)));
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
    /// The mask the shader draws, given all records.
    pub(super) fn coverage(&self, records: &Records) -> Vec<u8> {
        let (bits, shift) = (self.info >> 8 & 255, (self.info >> 16) as f32 * 0.25 - 0.75);
        let records = records.get(self.records);
        rows::coverage(records, bits, shift, (self.placement.width, self.placement.height))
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
            let (mut points, mut records) = (Points::default(), Records::default());
            let (bounds, _) = pen.path.bounds()?;
            pen.path.flatten(&bounds, &mut points);
            let size = (bounds.width(), bounds.height());
            let span = Rows::default().trace(&points, size, &mut records)?;
            Some((rows::coverage(records.get(span), rows::bits(size.0), 0., (width as u32, size.1)), size))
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
        let (mut points, mut records) = (Points::default(), Records::default());
        pen.path.flatten(&bounds, &mut points);
        let span = Rows::default().trace(&points, (bounds.width(), 0), &mut records).unwrap();
        assert_eq!(records.get(span), [[1, 1, 0, 0]]);
        // Neither is there an end to the lines of an outline, only to its size.
        pen.reset();
        pen.move_to(0., 0.);
        (0..5000).for_each(|i| pen.line_to(i as f32 / 5., (i % 2) as f32 * 1000.));
        pen.close();
        let (bounds, _) = pen.path.bounds().unwrap();
        pen.path.flatten(&bounds, &mut points);
        records.clear();
        assert!(Rows::default().trace(&points, (bounds.width(), bounds.height()), &mut records).is_none());
        assert_eq!(records.len, 0);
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
        let one = outlines.records.len;
        assert_eq!(outlines.records.chunks.len(), 1);
        let original = outlines.records.get(first.records).as_ptr();
        let mut masks = Vec::new();
        for phase in 0..4 {
            let outline = draw(&mut outlines, phase, 1000, phase > 1);
            assert_eq!((outline.records, outlines.records.len), (first.records, one));
            let sum: u32 = outline.coverage(&outlines.records).iter().map(|&v| u32::from(v)).sum();
            masks.push((outline.placement.left, sum));
        }
        // Only the pixels' own rounding tells their areas apart.
        assert!(
            masks.iter().all(|mask| mask.0 >= first.placement.left && mask.1.abs_diff(masks[0].1) < 200),
            "{masks:?}"
        );
        let other = draw(&mut outlines, 0, 2000, true);
        assert_eq!(other.records.start as usize, one);
        // The next line finds both.
        outlines.clear();
        let again = draw(&mut outlines, 0, 2000, true);
        assert_eq!((again.records, again.stamp), (other.records, other.stamp));
        // Only a new line starts over, once little room is left.
        while outlines.records.len <= Outlines::LIMIT {
            let chunk = outlines.records.allocate(Records::CHUNK).unwrap();
            chunk.resize(Records::CHUNK, [0; 4]);
            outlines.records.len += Records::CHUNK;
        }
        assert_eq!(outlines.records.get(first.records).as_ptr(), original);
        assert_eq!(draw(&mut outlines, 0, 2000, true).records, other.records);
        outlines.clear();
        assert_eq!(outlines.records.len, 0);
        assert_eq!(outlines.records.chunks[0].as_ptr(), original);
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
            let (mut points, mut rows) = (Points::default(), Rows::default());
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
                        let mut records = Records::default();
                        let span = rows.trace(points, size, &mut records).unwrap();
                        rows::coverage(records.get(span), rows::bits(size.0), shift, size)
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
