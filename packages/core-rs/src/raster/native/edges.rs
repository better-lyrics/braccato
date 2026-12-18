//! Prepare the line segments consumed by the GPU coverage shader.
//! Keep scaled outlines in font coordinates so all four x phases share an entry.
use super::{Coverage, Glyph, Key, Masks, Stamp};
use crate::layout::LineLayout;
use std::{
    borrow::Cow,
    cell::Cell,
    hash::{BuildHasher, Hash, Hasher},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};
use swash::{
    zeno::{Placement, Point},
    FontRef,
};

use skrifa::{
    instance::{LocationRef, NormalizedCoord, Size},
    outline::OutlinePen,
    OutlineGlyphCollection,
};
pub(super) mod variable;
type Edge = [f32; 4];

const MAX_EDGES: usize = 1024;
const MAX_SIDE: usize = 1024;

pub(super) struct Path {
    pub(super) stamp: u64,
    edges: Vec<Edge>,
    pub(super) last_used: Cell<u32>,
    resident: Cell<(u64, u32)>,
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

    fn new(pen: &Pen) -> Option<Self> {
        // Some non-whitespace clusters include an empty outline, e.g. a
        // zero-width formatting glyph. Keep it on the same path as its run.
        let (min, max) = if pen.min.x > pen.max.x { (Point::default(), Point::default()) } else { (pen.min, pen.max) };
        let top = max.y.ceil();
        let height = top - min.y.floor();
        if !(0.0..=MAX_SIDE as f32).contains(&height) || max.x - min.x > MAX_SIDE as f32 || pen.edges.len() > MAX_EDGES
        {
            return None;
        }
        // Leave the low two bits for the subpixel phase. A path can be
        // evicted while a stamp is still on a page, so its address isn't an id.
        static NEXT_STAMP: AtomicU64 = AtomicU64::new(4);
        let stamp = NEXT_STAMP.fetch_add(4, Ordering::Relaxed);
        Some(Self {
            stamp,
            last_used: Cell::default(),
            resident: Cell::default(),
            edges: bands(&pen.edges, top, height as usize)?,
            min,
            max,
        })
    }
}

/// Swash draws unhinted Skrifa outlines into a list of commands. Stream
/// those same commands into the edge builder, retaining only its scratch
/// allocation. Include control points in the bounds, as Swash does.
#[derive(Default)]
pub(super) struct Pen {
    edges: Vec<Edge>,
    start: Point,
    from: Point,
    min: Point,
    max: Point,
    open: bool,
}
impl Pen {
    fn reset(&mut self) {
        self.edges.clear();
        self.min = Point::new(f32::MAX, f32::MAX);
        self.max = Point::new(f32::MIN, f32::MIN);
        self.open = false;
    }
    fn point(&mut self, x: f32, y: f32) -> Point {
        // Wasm selects keep the current bound for a NaN without the
        // extra NaN handling in Rust's floating-point min and max.
        self.min.x = if x < self.min.x { x } else { self.min.x };
        self.min.y = if y < self.min.y { y } else { self.min.y };
        self.max.x = if x > self.max.x { x } else { self.max.x };
        self.max.y = if y > self.max.y { y } else { self.max.y };
        Point::new(x, y)
    }
    #[inline(always)]
    fn line(&mut self, to: Point) {
        // The extra entry signals an oversized path for CPU fallback.
        if to.y != self.from.y && self.edges.len() <= MAX_EDGES {
            self.edges.push([self.from.x, self.from.y, to.x, to.y]);
        }
        self.from = to;
    }
}
// The maximum deviation from each chord is bounded by max |P''| / (8 n²).
fn steps(curvature: f32) -> usize {
    (curvature / (8. * 0.05)).sqrt().ceil().clamp(1., 64.) as usize
}

// For a quadratic with second difference D, |P''| = 2|D|. Compare
// D·D to (0.2 n²)² to avoid two square roots on small curves. The ends
// include the rounding of both roots and the division in steps(). Each
// is the last f32 that still gives n segments, checked below.
const QUADRATIC_LIMITS: [f32; 7] =
    [0.040_000_014, 0.640_000_2, 3.240_000_2, 10.240_004, 25.000_006, 51.840_004, 96.040_01];

fn quadratic_steps(squared: f32) -> usize {
    for (i, &limit) in QUADRATIC_LIMITS.iter().enumerate() {
        if squared <= limit {
            return i + 1;
        }
    }
    steps(2. * squared.sqrt())
}

// All quadratics with the same subdivision count share these coefficients.
// Store only interior points for the common counts (1.4 KiB).
const TABLE_STEPS: usize = 16;
const fn quadratic(i: usize, n: usize) -> [f32; 3] {
    let t = i as f32 / n as f32;
    let s = 1. - t;
    [s * s, 2. * s * t, t * t]
}
const fn terms(n: usize) -> usize {
    n * (n - 1) / 2
}
const QUADRATICS: [[f32; 3]; terms(TABLE_STEPS)] = {
    let mut values = [[0.; 3]; terms(TABLE_STEPS)];
    let mut n = 2;
    while n <= TABLE_STEPS {
        let mut i = 1;
        while i < n {
            values[terms(n - 1) + i - 1] = quadratic(i, n);
            i += 1;
        }
        n += 1;
    }
    values
};

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.close();
        self.start = self.point(x, y);
        self.from = self.start;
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
        let n = quadratic_steps((origin - c * 2. + p).length_squared());
        if (1..=TABLE_STEPS).contains(&n) {
            let end = terms(n);
            for &[a, b, d] in &QUADRATICS[end + 1 - n..end] {
                self.line(origin * a + c * b + p * d);
            }
        } else {
            for i in 1..n {
                let [a, b, d] = quadratic(i, n);
                self.line(origin * a + c * b + p * d);
            }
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

/// Each row stores line crossings clipped in Y. Four headers fit into
/// one record. Fragment coverage then depends on the pixel's X only.
fn bands(edges: &[Edge], top: f32, height: usize) -> Option<Vec<Edge>> {
    if height == 0 {
        return Some(Vec::new());
    }
    // Small lyric glyphs fit both scratch arrays in a little over 1 KiB.
    // The same packing logic also handles oversized and complex outlines.
    if height <= 128 && edges.len() <= 160 {
        pack_rows(edges, top, height, &mut [0; 129], &mut [(0, 0); 160])
    } else {
        pack_rows(edges, top, height, &mut [0; MAX_SIDE + 1], &mut [(0, 0); MAX_EDGES])
    }
}

fn pack_rows(
    edges: &[Edge],
    top: f32,
    height: usize,
    counts: &mut [i32],
    spans: &mut [(u16, u16)],
) -> Option<Vec<Edge>> {
    let mut crossings = 0;
    // Count starts and ends. Steep and vertical edges cost two writes
    // even if they cross the entire glyph.
    let mut record = |first: usize, last: usize, span: &mut (u16, u16)| {
        if last < first {
            return None;
        }
        counts[first] += 1;
        counts[last] -= 1;
        *span = (first as u16, last as u16);
        crossings += last - first;
        Some(())
    };
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    let (edges_left, spans_left) = {
        use core::arch::wasm32::*;

        let (groups, rest) = edges.as_chunks::<4>();
        let (packed, tail) = spans[..edges.len()].as_chunks_mut::<4>();
        // Classify four edges before updating the shared row counts.
        // pmax(b, a) and pmin(a, b) make the same choices as the scalar
        // comparison below, including ties and unordered coordinates.
        let limit = u32x4_splat(height as u32);
        let rows = |y| u32x4_min(limit, u32x4_trunc_sat_f32x4(y));
        for (c, dest) in groups.iter().zip(packed) {
            let a = f32x4(c[0][1], c[1][1], c[2][1], c[3][1]);
            let b = f32x4(c[0][3], c[1][3], c[2][3], c[3][3]);
            let first = rows(f32x4_sub(f32x4_splat(top), f32x4_pmax(b, a)));
            let last = rows(f32x4_ceil(f32x4_sub(f32x4_splat(top), f32x4_pmin(a, b))));
            let span = |x, y| (x as usize, y as usize);
            let lanes = [
                span(u32x4_extract_lane::<0>(first), u32x4_extract_lane::<0>(last)),
                span(u32x4_extract_lane::<1>(first), u32x4_extract_lane::<1>(last)),
                span(u32x4_extract_lane::<2>(first), u32x4_extract_lane::<2>(last)),
                span(u32x4_extract_lane::<3>(first), u32x4_extract_lane::<3>(last)),
            ];
            for ((first, last), span) in lanes.into_iter().zip(dest) {
                record(first, last, span)?;
            }
        }
        (rest, tail)
    };
    #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
    let (edges_left, spans_left) = (edges, &mut spans[..]);
    for (&[_, ay, _, by], span) in edges_left.iter().zip(spans_left) {
        let (hi, lo) = if ay > by { (ay, by) } else { (by, ay) };
        let first = ((top - hi) as usize).min(height);
        let last = ((top - lo).ceil() as usize).min(height);
        record(first, last, span)?;
    }
    // Keep the CPU fallback boundary unchanged at two row entries per record.
    if crossings + height.div_ceil(2) > 16384 {
        return None;
    }
    // A 2x2 fragment quad can also fetch the row just below the mask.
    // Give that lane a zero count, never the bits of the first edge.
    let headers = (height + 1).div_ceil(4);
    let mut data = vec![[0.; 4]; headers + crossings];
    let mut offset = headers;
    let mut n = 0;
    // At most 16,384 records and 1,024 crossings. Both values fit in
    // sixteen bits, including the offset of an empty trailing row.
    let rows = bytemuck::cast_slice_mut::<Edge, u32>(&mut data[..headers]);
    for (row, header) in counts[..height].iter_mut().zip(rows) {
        n += *row;
        *header = offset as u32 | ((n as u32) << 16);
        offset += n as usize;
        *row = offset as i32;
    }
    // Fill from the end of each row, reusing the counters as cursors.
    let mut emit = |row: usize, x: f32, next_x: f32, h: f32| {
        let (l, r) = if x < next_x { (x, next_x) } else { (next_x, x) };
        let width = r - l;
        counts[row] -= 1;
        data[counts[row] as usize] = [l, r, h, h / if width > 0.000001 { width } else { 0.000001 }];
    };
    for (&[ax, ay, bx, by], &(first, last)) in edges.iter().zip(spans.iter()) {
        let (first, last) = (first as usize, last as usize);
        // A segment shorter than a pixel often needs no intersection.
        // A rounded (top - end_y) can land exactly on a row boundary,
        // so compare the actual endpoint before skipping the clip.
        let mut boundary = top - (first + 1) as f32;
        if first + 1 == last && ay >= boundary && by >= boundary {
            emit(first, ax, bx, by - ay);
            continue;
        }
        let (mut x, mut y, end_x, end_y, sign) = if by > ay { (bx, by, ax, ay, 1.) } else { (ax, ay, bx, by, -1.) };
        let slope = (bx - ax) / (by - ay);
        for i in first..last {
            let (next_x, next_y) =
                if boundary > end_y { (ax + (boundary - ay) * slope, boundary) } else { (end_x, end_y) };
            emit(i, x, next_x, (y - next_y) * sign);
            (x, y) = (next_x, next_y);
            boundary -= 1.;
        }
    }
    Some(data)
}

// Limit a single eviction to a fraction of the cache. During exact-weight
// playback, dropping every outline at once can stall the animation frame.
const SHARDS: usize = 8;

#[derive(Default)]
pub(super) struct Paths {
    shards: [PathShard; SHARDS],
    expanded: bool,
    // Count new entries across the shards. Cache hits, including those from
    // the exact sample table, refresh a timestamp without a linked list.
    pub(super) clock: u32,
}

// A simple glyph in one face has fixed contour endpoints and point flags.
// Weight and size affect the pen only through the scaled F26.6 points.
// Compare every byte on a hit, including when two hashes coincide.
#[derive(PartialEq, Eq)]
enum OutlineKey<'a> {
    Raw(Key),
    Scaled { font: [u64; 2], glyph: u16, hash: u64, points: Cow<'a, [u8]> },
}

impl Hash for OutlineKey<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        // Reuse the point hash used for sharding on lookup and insertion.
        match self {
            Self::Raw(key) => key.hash(state),
            Self::Scaled { font, glyph, hash, .. } => (font, glyph, hash).hash(state),
        }
    }
}

impl OutlineKey<'_> {
    fn bytes(&self) -> usize {
        match self {
            Self::Raw(_) => 0,
            Self::Scaled { points, .. } => points.len(),
        }
    }
}

#[derive(Default)]
struct PathShard {
    // Mark hits so the next sweep can keep frequently drawn outlines.
    entries: foldhash::HashMap<OutlineKey<'static>, Rc<Path>>,
    bytes: usize,
}

impl Paths {
    // While the CPU image cache is empty, exact animations can borrow
    // space for their many distinct outlines. Reclaim it before the first
    // fallback image so the two caches still fit the same combined budget.
    pub(super) fn reserve_images(&mut self) {
        if self.expanded {
            self.expanded = false;
            for shard in &mut self.shards {
                shard.trim(PathShard::BYTES, self.clock);
            }
        }
    }

    fn limit(&self) -> usize {
        if self.expanded {
            PathShard::EXPANDED
        } else {
            PathShard::BYTES
        }
    }

    fn scaled(&mut self, key: &Key, points: &[u8], build: impl FnOnce() -> Option<Path>) -> Option<Rc<Path>> {
        let hash = foldhash::fast::FixedState::default().hash_one(points);
        let now = self.clock;
        let limit = self.limit();
        let shard = &mut self.shards[hash as usize % SHARDS];
        let (font, glyph) = (key.font, key.glyph);
        let search = OutlineKey::Scaled { font, glyph, hash, points: Cow::Borrowed(points) };
        if let Some(hit) = shard.entries.get(&search) {
            hit.last_used.set(now);
            return Some(hit.clone());
        }
        let path = Rc::new(build()?);
        let id = OutlineKey::Scaled { font, glyph, hash, points: Cow::Owned(points.to_vec()) };
        shard.entries.insert(id, path.clone());
        shard.bytes += points.len();
        let next = now.wrapping_add(1);
        shard.account(&path, limit, next);
        self.clock = next;
        Some(path)
    }

    fn get_or_draw(&mut self, key: &Key, build: impl FnOnce() -> Option<Path>) -> Option<Rc<Path>> {
        let now = self.clock;
        let limit = self.limit();
        let shard = self.shard(key);
        let entry = match shard.entries.entry(OutlineKey::Raw(key.clone())) {
            std::collections::hash_map::Entry::Occupied(hit) => {
                let path = hit.get();
                path.last_used.set(now);
                return Some(path.clone());
            }
            std::collections::hash_map::Entry::Vacant(entry) => entry,
        };
        let path = Rc::new(build()?);
        entry.insert(path.clone());
        let next = now.wrapping_add(1);
        shard.account(&path, limit, next);
        self.clock = next;
        Some(path)
    }

    fn shard(&mut self, key: &Key) -> &mut PathShard {
        // Spread both a changing weight on one letter and many letters at
        // the same weight. The full key still decides every lookup.
        let coord = key.coords.first().copied().unwrap_or(0);
        let pair = (coord as u32) << 16 | u32::from(key.glyph);
        let index = pair.wrapping_mul(0x9e37_79b9) >> (u32::BITS - SHARDS.ilog2());
        &mut self.shards[index as usize]
    }
}

impl PathShard {
    const BYTES: usize = 8 * 1024 * 1024 / SHARDS;
    const EXPANDED: usize = 16 * 1024 * 1024 / SHARDS;
    const ENTRIES: usize = 8192 / SHARDS;

    fn account(&mut self, path: &Path, limit: usize, now: u32) {
        path.last_used.set(now);
        self.bytes += path.edges.capacity() * size_of::<Edge>();
        self.trim(limit, now);
    }

    fn trim(&mut self, limit: usize, now: u32) {
        if self.bytes < limit && self.entries.len() < Self::ENTRIES {
            return;
        }

        // Keep roughly the newest five eighths of a cache's worth of paths.
        // A busy line can touch most of them before it repeats a weight.
        // Always free space even when all samples were touched recently.
        let window = (self.entries.len() * SHARDS * 5 / 8) as u32;
        let mut bytes = 0;
        let mut count = 0;
        self.entries.retain(|id, path| {
            if now.wrapping_sub(path.last_used.get()) >= window || count >= Self::ENTRIES * 3 / 4 {
                return false;
            }
            let size = id.bytes() + path.edges.capacity() * size_of::<Edge>();
            if bytes + size > limit * 15 / 16 {
                return false;
            }
            bytes += size;
            count += 1;
            true
        });
        self.bytes = bytes;
    }
}

impl Masks {
    pub(super) fn path<'a>(
        &mut self,
        font: FontRef<'a>,
        key: &Key,
        outlines: &mut Option<OutlineGlyphCollection<'a>>,
        animating: bool,
    ) -> Option<Rc<Path>> {
        if animating {
            if let Some(glyph) = self.templates.scale(font.data, key) {
                self.paths.expanded |= self.cache.is_empty();
                if let Some(path) = self.paths.scaled(key, glyph.bytes(), || {
                    self.pen.reset();
                    if !glyph.draw(&mut self.pen) {
                        return None;
                    }
                    self.pen.close();
                    Path::new(&self.pen)
                }) {
                    return Some(path);
                }
            }
        }
        self.paths.get_or_draw(key, || {
            // Resolve font tables once per run, on its first miss. Cached
            // variable contours need no further font table lookups.
            let collection = match outlines {
                Some(collection) => collection,
                None => outlines.insert(OutlineGlyphCollection::new(
                    &skrifa::FontRef::from_index(font.data, key.font[1] as u32).ok()?,
                )),
            };
            self.coords.clear();
            self.coords.extend(key.coords.iter().copied().map(NormalizedCoord::from_bits));
            let location = LocationRef::new(&self.coords);
            let size = Size::new(f32::from_bits(key.size));
            self.pen.reset();
            collection.get(skrifa::GlyphId::from(key.glyph))?.draw((size, location), &mut self.pen).ok()?;
            self.pen.close();
            Path::new(&self.pen)
        })
    }
}

/// Each stamp refers to a shared outline. No edge data is copied until the
/// destination page and the current GPU buffer generation are known.
pub struct Batch {
    glyphs: Vec<Instance>,
    max_records: usize,
}

struct Instance {
    path: Rc<Path>,
    rect: Edge,
    info: Edge,
}

impl Batch {
    pub(crate) fn len(&self) -> u32 {
        self.glyphs.len() as u32
    }
}

pub(crate) fn batch(layout: &LineLayout, stamps: Vec<Stamp>) -> Option<Batch> {
    const LIMIT: usize = 8 * 1024 * 1024 / size_of::<Edge>();
    if stamps.is_empty() || stamps.len() > LIMIT / 2 {
        return None;
    }
    let mut max_records = 1 + stamps.len() * 2;
    let mut glyphs = Vec::with_capacity(stamps.len());
    for stamp in stamps {
        let (x, y) = stamp.position(layout);
        let Glyph::Edges(path, phase) = stamp.glyph else { return None };
        max_records += path.edges.len();
        let p = path.placement(phase);
        let channel = match stamp.coverage {
            Coverage::Weight(index) => index,
            Coverage::All => 3,
            Coverage::Replace => 4,
        };
        glyphs.push(Instance {
            path,
            rect: [x, y, p.width as f32, p.height as f32],
            info: [0., channel as f32, p.left as f32 - phase as f32 * 0.25, p.top as f32],
        });
    }
    // Only count unique outlines on the exceptional path. A long repeated
    // string can fit easily despite exceeding the conservative bound.
    if max_records > LIMIT {
        let mut seen = std::collections::HashSet::new();
        max_records = 1 + glyphs.len() * 2;
        for glyph in &glyphs {
            if seen.insert(Rc::as_ptr(&glyph.path)) {
                max_records += glyph.path.edges.len();
                if max_records > LIMIT {
                    return None;
                }
            }
        }
    }
    Some(Batch { glyphs, max_records })
}

/// Append instances and previously unseen outlines together, in one write per
/// frame. Once full, start again at zero after submitting all outstanding draws.
/// Old path offsets can never alias new data, even after replacing the device.
#[derive(Default)]
pub(crate) struct Geometry {
    generation: u64,
    uploaded: usize,
    pub(crate) pending: Vec<Edge>,
}

impl Geometry {
    pub(crate) const CAPACITY: usize = 4 * 1024 * 1024;
    pub(crate) fn offset(&self) -> u64 {
        (self.uploaded * size_of::<Edge>()) as u64
    }
    pub(crate) fn fits(&self, batch: &Batch, edits: usize) -> bool {
        (self.uploaded + self.pending.len() + batch.max_records + 2 * edits) * size_of::<Edge>() <= Self::CAPACITY
    }
    pub(crate) fn reset(&mut self) {
        self.pending.clear();
        self.uploaded = 0;
    }
    pub(crate) fn submitted(&mut self) {
        self.uploaded += self.pending.len();
        self.pending.clear();
        // Leave room for a typical animated frame. Rolling over here avoids
        // a second queue submission in the middle of the next frame.
        if self.uploaded * size_of::<Edge>() > Self::CAPACITY - 256 * 1024 {
            self.reset();
        }
    }
    pub(crate) fn append(
        &mut self,
        batch: Batch,
        at: (u32, u32),
        page: (u32, u32),
        edits: &[crate::raster::MaskEdit],
    ) -> std::ops::Range<u32> {
        if self.uploaded == 0 && self.pending.is_empty() {
            static NEXT: AtomicU64 = AtomicU64::new(1);
            self.generation = NEXT.fetch_add(1, Ordering::Relaxed);
            self.pending.push([page.0 as f32, page.1 as f32, 0., 0.]);
        }
        // The shader fetches instance i at 1 + 2*i, even after odd-sized outlines.
        if (self.uploaded + self.pending.len()).is_multiple_of(2) {
            self.pending.push([0.; 4]);
        }
        let base = self.pending.len();
        let start = ((self.uploaded + base) / 2) as u32;
        self.pending.reserve(2 * (batch.glyphs.len() + edits.len()));
        // Only separate clears need an instance with a zero path offset.
        for edit in edits {
            if edit.clear {
                let [x, y, w, h] = edit.rect;
                self.pending.push([(at.0 + x) as f32, (at.1 + y) as f32, w as f32, h as f32]);
                self.pending.push([0.; 4]);
            }
        }
        let count = batch.len() + ((self.pending.len() - base) / 2) as u32;
        let base = self.pending.len();
        self.pending.resize(base + 2 * batch.glyphs.len(), [0.; 4]);
        for (i, Instance { path, mut rect, mut info }) in batch.glyphs.into_iter().enumerate() {
            let (generation, mut offset) = path.resident.get();
            if generation != self.generation {
                offset = (self.uploaded + self.pending.len()) as u32;
                self.pending.extend_from_slice(&path.edges);
                path.resident.set((self.generation, offset));
            }
            rect[0] += at.0 as f32;
            rect[1] += at.1 as f32;
            info[0] = offset as f32;
            self.pending[base + 2 * i] = rect;
            self.pending[base + 2 * i + 1] = info;
        }
        start..start + count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cache_key(face: u64) -> Key {
        Key { font: [face, 0], glyph: 7, ..Key::default() }
    }

    #[test]
    fn exact_samples_check_both_sizes_and_release_evicted_outlines() {
        use super::super::{SampleKey, Samples};
        let mut samples = Samples::default();
        let key = SampleKey {
            font: [3, 0],
            device_size: 48f32.to_bits(),
            layout_size: 32f32.to_bits(),
            glyph: 19,
            coord: 3000,
            base: Some(0),
        };
        assert!(samples.get(key, 37).is_none());
        assert!(samples.0.is_empty());
        let path = Rc::new(Path::new(&Pen::default()).unwrap());
        samples.insert(key, 0.25, &path);
        assert_eq!(path.last_used.get(), 0);
        let collision = SampleKey { font: [3, 1], ..key };
        for other in [
            collision,
            SampleKey { font: [4, 0], ..key },
            SampleKey { layout_size: 40f32.to_bits(), ..key },
            SampleKey { device_size: 49f32.to_bits(), ..key },
            SampleKey { base: None, ..key },
            SampleKey { base: Some(500), ..key },
            SampleKey { coord: -3000, ..key },
            SampleKey { glyph: 23, ..key },
        ] {
            assert!(samples.get(other, 37).is_none());
        }
        let (delta, same) = samples.get(key, 37).unwrap();
        assert_eq!(delta, 0.25);
        assert!(Rc::ptr_eq(&path, &same));
        assert_eq!(path.last_used.get(), 37);
        assert_eq!(collision.index(), key.index());
        samples.insert(collision, -0.25, &path);
        assert!(samples.get(key, 37).is_none());
        assert_eq!(samples.get(collision, 37).unwrap().0, -0.25);
        drop((path, same));
        assert!(samples.get(collision, 37).is_none());
    }

    #[test]
    fn scaled_cache_matches_the_whole_outline_in_its_face() {
        let mut paths = Paths::default();
        let mut key = cache_key(1);
        let draw = || Path::new(&Pen::default());
        let points = [1; 16];
        let original = paths.scaled(&key, &points, draw).unwrap();
        key.coords.push(57);
        key.size = 30f32.to_bits();
        let same = paths.scaled(&key, &points, || panic!("rebuilt an identical outline")).unwrap();
        assert!(Rc::ptr_eq(&original, &same));
        let mut changed = points;
        changed[15] += 1;
        let different = paths.scaled(&key, &changed, draw).unwrap();
        let raw = paths.get_or_draw(&key, draw).unwrap();
        key.glyph += 1;
        let other_glyph = paths.scaled(&key, &points, draw).unwrap();
        key.glyph -= 1;
        key.font[1] += 1;
        let other_face = paths.scaled(&key, &points, draw).unwrap();
        for path in [different, raw, other_glyph, other_face] {
            assert!(!Rc::ptr_eq(&original, &path));
        }
        assert_eq!(paths.shards.iter().map(|s| s.bytes).sum::<usize>(), 4 * points.len());
    }

    #[test]
    fn image_fallback_returns_the_borrowed_outline_budget() {
        let mut paths = Paths { expanded: true, ..Default::default() };
        let points = vec![0; PathShard::BYTES];
        let path = paths.scaled(&cache_key(1), &points, || Path::new(&Pen::default())).unwrap();
        assert!(paths.shards.iter().any(|s| s.bytes >= PathShard::BYTES));
        paths.reserve_images();
        assert_eq!(paths.limit(), PathShard::BYTES);
        assert!(paths.shards.iter().all(|s| s.bytes == 0 && s.entries.is_empty()));
        assert!(path.edges.is_empty());
    }

    #[test]
    fn outline_sweeps_keep_recent_hits_across_wrap_and_leave_queued_paths_valid() {
        let mut paths = Paths::default();
        let block = PathShard::BYTES / 4;
        let draw = || {
            Some(Path {
                stamp: 4,
                edges: vec![[1.; 4]; block / size_of::<Edge>()],
                last_used: Cell::default(),
                resident: Cell::default(),
                min: Point::default(),
                max: Point::default(),
            })
        };
        // The same glyph in different faces lands in one shard, but each
        // face needs a distinct outline. Touch only the first one again.
        paths.clock = u32::MAX - 16;
        let hot = paths.get_or_draw(&cache_key(0), draw).unwrap();
        let queued = paths.get_or_draw(&cache_key(1), draw).unwrap();
        paths.get_or_draw(&cache_key(2), draw).unwrap();

        // Let other shards age these entries past the sweep boundary.
        paths.clock = paths.clock.wrapping_add(40);
        let hit = paths.get_or_draw(&cache_key(0), || panic!("redrew a hit")).unwrap();
        assert!(Rc::ptr_eq(&hot, &hit));
        assert!(!Rc::ptr_eq(&hot, &queued));
        paths.get_or_draw(&cache_key(3), draw).unwrap();

        let shard = paths.shard(&cache_key(0));
        assert_eq!((shard.entries.len(), shard.bytes), (2, 2 * block));
        assert!(Rc::ptr_eq(&hot, &shard.entries[&OutlineKey::Raw(cache_key(0))]));
        assert!(shard.entries.contains_key(&OutlineKey::Raw(cache_key(3))));
        assert!(!shard.entries.contains_key(&OutlineKey::Raw(cache_key(1))));
        paths.clock += 40;
        paths.get_or_draw(&cache_key(4), draw).unwrap();
        paths.get_or_draw(&cache_key(5), draw).unwrap();
        let shard = paths.shard(&cache_key(0));
        assert_eq!((shard.entries.len(), shard.bytes), (2, 2 * block));
        assert!(!shard.entries.contains_key(&OutlineKey::Raw(cache_key(0))));
        assert_eq!(queued.edges[0], [1.; 4]);
    }

    #[test]
    fn even_hot_empty_outlines_leave_room_for_new_glyphs() {
        let mut paths = Paths::default();
        let mut pen = Pen::default();
        pen.reset();
        for face in 0..PathShard::ENTRIES {
            let key = cache_key(face as u64);
            paths.get_or_draw(&key, || Path::new(&pen)).unwrap();
            if face + 1 < PathShard::ENTRIES {
                paths.get_or_draw(&key, || panic!("redrew an empty glyph")).unwrap();
            }
        }
        let shard = paths.shard(&cache_key(0));
        assert_eq!(shard.entries.len(), PathShard::ENTRIES * 3 / 4);
        assert_eq!(shard.bytes, 0);
    }

    #[test]
    fn outlines_persist_between_submissions_but_not_across_resets() {
        let path = Rc::new(Path {
            stamp: 4,
            edges: vec![[7.; 4]; 3],
            last_used: Cell::default(),
            resident: Cell::default(),
            min: Point::default(),
            max: Point::default(),
        });
        let batch = || Batch {
            glyphs: vec![Instance { path: path.clone(), rect: [1., 2., 3., 4.], info: [0., 3., 0., 0.] }],
            max_records: 6,
        };
        let mut geometry = Geometry::default();
        assert_eq!(geometry.append(batch(), (0, 0), (128, 64), &[]), 0..1);
        assert_eq!(geometry.pending[2][0], 3.);
        assert_eq!(geometry.pending.len(), 6);
        geometry.submitted();
        assert_eq!(geometry.append(batch(), (9, 8), (128, 64), &[]), 3..4);
        assert_eq!(geometry.pending, [[0.; 4], [10., 10., 3., 4.], [3., 3., 0., 0.]]);
        geometry.reset();
        assert_eq!(geometry.append(batch(), (0, 0), (256, 64), &[]), 0..1);
        assert_eq!(geometry.pending[0][0], 256.);
        assert_eq!(&geometry.pending[3..], &path.edges);
        geometry.reset();
        assert_eq!(
            geometry.append(
                batch(),
                (9, 8),
                (256, 64),
                &[crate::raster::MaskEdit { rect: [1, 3, 7, 11], clear: true }]
            ),
            0..2
        );
        assert_eq!(geometry.pending[1], [10., 11., 7., 11.]);
        assert_eq!(geometry.pending[2], [0.; 4]);
        assert_eq!(geometry.pending[4][0], 5.);
        geometry.uploaded = Geometry::CAPACITY / 16;
        assert!(!geometry.fits(&batch(), 0));
        geometry.submitted();
        assert_eq!(geometry.offset(), 0);
        assert_eq!(geometry.append(batch(), (0, 0), (256, 64), &[]), 0..1);
        assert_eq!(&geometry.pending[3..], &path.edges);
    }

    #[test]
    fn bands_cover_each_intersected_row_once_in_either_direction() {
        let top = [1., 5., 2., 3.];
        let bottom = [2., 0., 1., 3.];
        let long = [4., 4.5, 6., 0.25];
        let data = bands(&[top, bottom, long], 5., 5).unwrap();
        for row in 0..5 {
            let header = data[row / 4][row % 4].to_bits();
            let start = (header & 0xffff) as usize;
            let len = (header >> 16) as usize;
            assert_eq!(len, 2);
            let long = data[start];
            assert_eq!(long[2], [-0.5, -1., -1., -1., -0.75][row]);
            assert!(long[0] >= 4. && long[1] <= 6.);
            let other = data[start + 1];
            assert_eq!(other[2], if row < 2 { -1. } else { 1. });
            assert!(other[0] >= 1. && other[1] <= 2.);
        }
    }

    #[test]
    fn band_boundaries_include_only_nonempty_intersections() {
        let cases = [0., 0.125, 1.9999, 2., 2.0001, 4., 6.5, 7., 8., 10.];
        for a in cases {
            for b in cases {
                if a == b {
                    continue;
                }
                let edge = [0., a, 1., b];
                let data = bands(&[edge], 10., 10).unwrap();
                for row in 0..10 {
                    let header = data[row / 4][row % 4].to_bits();
                    let offset = (header & 0xffff) as usize;
                    let count = (header >> 16) as f32;
                    let top = 10. - row as f32;
                    let hit = a.max(b) > top - 1. && a.min(b) < top;
                    assert_eq!(count, if hit { 1. } else { 0. });
                    if hit {
                        let [l, r, h, k] = data[offset];
                        assert!((0.0..=1.).contains(&l) && r >= l && r <= 1.000001);
                        assert_eq!(h, (b - (top - 1.)).clamp(0., 1.) - (a - (top - 1.)).clamp(0., 1.));
                        assert_eq!(k, h / (r - l).max(0.000001));
                    }
                }
            }
        }
    }

    #[test]
    fn quadratic_subdivisions_match_the_curvature_bound_at_every_cutoff() {
        let reference = |squared: f32| steps(2. * squared.sqrt());
        for (i, limit) in QUADRATIC_LIMITS.into_iter().enumerate() {
            assert_eq!(reference(limit), i + 1);
            assert_eq!(reference(limit.next_up()), i + 2);
            for value in [limit.next_down(), limit, limit.next_up()] {
                assert_eq!(quadratic_steps(value), reference(value));
            }
        }
        for value in [0., 130., 1000., f32::MAX, f32::INFINITY, f32::NAN] {
            assert_eq!(quadratic_steps(value), reference(value));
        }
    }

    #[test]
    fn pen_closes_contours_bounds_controls_and_reuses_empty_paths() {
        let mut pen = Pen::default();
        pen.reset();
        pen.move_to(1., 2.);
        pen.line_to(2., 4.);
        pen.move_to(3., 1.);
        pen.quad_to(5., 5., 4., 3.);
        pen.close();
        let path = Path::new(&pen).unwrap();
        assert_eq!(path.min, Point::new(1., 1.));
        assert_eq!(path.max, Point::new(5., 5.));
        assert_eq!(pen.edges[1], [2., 4., 1., 2.]);
        assert_eq!(pen.edges.last(), Some(&[4., 3., 3., 1.]));
        pen.reset();
        let empty = Path::new(&pen).unwrap();
        assert_eq!(empty.placement(0).width, 0);
        assert!(empty.edges.is_empty());
    }

    #[test]
    fn packed_headers_end_with_an_empty_row_even_at_record_boundaries() {
        assert!(bands(&[], 0., 0).unwrap().is_empty());
        for height in [1, 3, 4, 5, 8, MAX_SIDE] {
            let edges = [[1., height as f32, 2., 0.]];
            let data = bands(&edges, height as f32, height).unwrap();
            let headers = (height + 1).div_ceil(4);
            assert_eq!(data.len(), headers + height);
            let rows = bytemuck::cast_slice::<Edge, u32>(&data[..headers]);
            for (i, &row) in rows[..height].iter().enumerate() {
                assert_eq!(row >> 16, 1);
                assert_eq!((row & 0xffff) as usize, headers + i);
            }
            assert_eq!(rows[height], 0);
        }
        let data = bands(&[[0., 1., 1., 0.]; MAX_EDGES], 1., 1).unwrap();
        assert_eq!((data[0][0].to_bits() >> 16) as usize, MAX_EDGES);
    }

    #[test]
    fn packing_does_not_change_the_crossing_limit_for_gpu_masks() {
        let mut edges = vec![[1., 1024., 2., 0.]; 15];
        edges.push([1., 512., 2., 0.]);
        assert!(bands(&edges, 1024., 1024).is_some());
        edges[15][1] += 1.;
        assert!(bands(&edges, 1024., 1024).is_none());
    }

    #[test]
    fn oversized_band_tables_fall_back_before_upload() {
        assert!(bands(&[[1., 1024., 2., 0.]; 33], 1024., 1024).is_none());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[ignore = "requires a native wgpu adapter"]
    fn a_replacement_can_erase_and_restore_coverage_without_clearing_the_cell() {
        use crate::gpu::{Gpu, Quad};
        use crate::raster::{MaskEdit, Pixels};
        // Vary the ink inside one fixed quad. In particular the right half must
        // return to transparent when replacing the wide stem with a narrow one.
        let stem = |width, channel| {
            let edges = bands(&[[0., 0., 0., 8.], [width, 8., width, 0.]], 8., 8).unwrap();
            let max_records = edges.len() + 3;
            let path = Rc::new(Path {
                stamp: 4,
                edges,
                last_used: Cell::default(),
                resident: Cell::default(),
                min: Point::default(),
                max: Point::new(8., 8.),
            });
            let glyph = Instance { path, rect: [0., 0., 8., 8.], info: [0., channel, 0., 8.] };
            Batch { glyphs: vec![glyph], max_records }
        };
        let mut gpu = pollster::block_on(Gpu::offscreen()).unwrap();
        gpu.resize(8., 8., 1.);
        for sampled in [false, true] {
            gpu.set_sampled_masks(sampled);
            let mut mask = gpu.upload_line(Pixels::Edges(stem(8., 3.), 8, 8)).unwrap();
            let mut canvas = [Quad {
                rect: [0., 0., 8., 8.],
                uv: [0., 0., 8., 8.],
                unlit: [1.; 4],
                lit: [1.; 4],
                wave: [0., 0., Quad::TEXT, 0.],
                ..Default::default()
            }];
            mask.place(&mut canvas);
            for width in [8, 4, 7, 2, 8] {
                let edits = vec![MaskEdit { rect: [0, 0, 8, 8], clear: false }];
                assert!(gpu.patch_line(&mut mask, stem(width as f32, 4.), edits));
                gpu.draw(&canvas, &[], &[], (0, 0), false);
                let pixels = gpu.readback().unwrap();
                assert_eq!(pixels.len(), 8 * 8 * 4);
                for (i, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
                    assert_eq!(*pixel, [if i % 8 < width { 255 } else { 0 }; 4]);
                }
            }
        }
    }

    #[test]
    fn font_tables_follow_the_blob_and_collection_index() {
        use crate::layout::{native::Typesetter, Ink};

        let theme = crate::program::ThemeProgram::default().theme(10.);
        let lyric = crate::model::Lyric { words: "W".into(), duration_ms: 1000., ..Default::default() };
        let song = crate::song::build_song(&[lyric], &[], &Default::default(), &theme.settings, Default::default());
        let mut fonts = Typesetter::bundled();
        fonts.measure(640., false, &song, &theme).unwrap();
        let mut layout = fonts.take_line(0, &song.lines[0], &theme).unwrap();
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
            let stamps = masks.prepare(&mut layout, 1., true, None)?;
            let face = masks.face?;
            Some((face.key, stamps[0].left, stamps[0].top))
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
    fn repeated_exact_weights_keep_each_phase_and_base_advance() {
        use crate::layout::{native::Typesetter, Ink, Owner};
        let mut theme = crate::program::ThemeProgram::default().theme(10.);
        theme.weight_stages = crate::weights::Stages::Exact;
        theme.pulse.weight = 100.;
        let lyric = crate::model::Lyric { words: "W".into(), duration_ms: 1000., ..Default::default() };
        let song = crate::song::build_song(&[lyric], &[], &Default::default(), &theme.settings, Default::default());
        let mut fonts = Typesetter::bundled();
        fonts.measure(640., false, &song, &theme).unwrap();
        let mut layout = fonts.take_line(0, &song.lines[0], &theme).unwrap();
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
        let patched = masks.prepare(&mut layout, 1., true, Some(&mut Vec::new())).unwrap();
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
            let changed = masks.prepare(&mut layout, 1., true, Some(&mut edits)).unwrap();
            assert_eq!((changed.len(), edits.len()), (expected, expected));
        }
        let full = Masks::default().prepare(&mut layout, 1., true, None).unwrap();
        assert_eq!(full.len(), patched.len());
        let mut phases = [false; 4];
        for (a, b) in patched.iter().zip(&full) {
            let (Glyph::Edges(path, phase), Glyph::Edges(fresh, expected)) = (&a.glyph, &b.glyph) else {
                unreachable!()
            };
            assert_eq!((a.left, a.top, phase), (b.left, b.top, expected));
            assert_eq!(path.edges, fresh.edges);
            phases[*phase as usize] = true;
        }
        assert!(phases.into_iter().all(|p| p));
        layout.exact_weights[0] += 0.0001;
        assert!(masks.prepare(&mut layout, 1., true, Some(&mut Vec::new())).unwrap().is_empty());
        // Use a cold path cache to force a new outline at the same bounds.
        layout.slots[0].placement.mask_weight = f32::NAN;
        layout.slots[0].placement.mask_coord = None;
        let mut edits = Vec::new();
        let mut fresh = Masks::default();
        let changed = fresh.prepare(&mut layout, 1., true, Some(&mut edits)).unwrap();
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].coverage, Coverage::Replace);
        assert_eq!(edits.len(), 1);
        assert!(!edits[0].clear);
        // A smaller new quad cannot erase the border of a larger old one.
        let old = &mut layout.slots[0].placement;
        old.crop.as_mut().unwrap().w += 1.;
        old.mask_weight = f32::NAN;
        old.mask_coord = None;
        edits.clear();
        let changed = fresh.prepare(&mut layout, 1., true, Some(&mut edits)).unwrap();
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].coverage, Coverage::All);
        assert!(edits[0].clear);
        let Ink::Native(shape, _, _) = &mut layout.slots[0].ink else { unreachable!() };
        shape.glyphs.push(shape.glyphs[0]);
        for _ in 0..2 {
            layout.slots[0].placement.mask_weight = f32::NAN;
            layout.slots[0].placement.mask_coord = None;
            let mut edits = Vec::new();
            assert_eq!(masks.prepare(&mut layout, 1., true, Some(&mut edits)).unwrap().len(), 2);
            assert_eq!(edits.len(), 1);
            assert!(edits[0].clear);
            assert_eq!(layout.slots[0].placement.mask_stamp, 0);
        }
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
        let mut outlines = None;
        for c in ['A', 'g', 'í', 'o', 'W'] {
            let glyph = font.charmap().map(c);
            assert_ne!(glyph, 0);
            let key = |phase| Key { phase, font: [0, 0], size: 32.5_f32.to_bits(), coords: Default::default(), glyph };
            let path = masks.path(font, &key(0), &mut outlines, false).unwrap();
            for phase in 0..4 {
                assert!(Rc::ptr_eq(&path, &masks.path(font, &key(0), &mut outlines, false).unwrap()));
                let a = path.placement(phase);
                let b = masks.image(font, key(phase)).placement;
                assert_eq!((a.left, a.top, a.width, a.height), (b.left, b.top, b.width, b.height), "{c} phase {phase}");
            }
        }
    }

    #[test]
    fn cached_variations_match_font_scaler() {
        let paths = std::env::var_os("BRACCATO_TEST_FONTS").unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("fonts/noto-sans-latin-wght-normal.woff2")
                .into_os_string()
        });
        let mut total = 0;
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
            let font = skrifa::FontRef::from_index(&data, 0).unwrap();
            let outlines = OutlineGlyphCollection::new(&font);
            let mut templates = variable::Templates::default();
            let (mut pen, mut direct) = (Pen::default(), Pen::default());
            let mut tested = 0;

            for glyph in 0..f.metrics(&[]).glyph_count {
                for size in [27.25f32, 51.382, 111.425] {
                    for weight in [100f32, 245.45, 312.50, 411.234, 512.73, 571.921, 638.7856, 763.66, 826.888, 900.] {
                        let coord = axis.normalize(weight);
                        let key = Key {
                            phase: 0,
                            font: [0, 0],
                            size: size.to_bits(),
                            coords: smallvec::smallvec![coord],
                            glyph,
                        };
                        pen.reset();
                        if templates.scale(&data, &key).is_some_and(|g| g.draw(&mut pen)) {
                            pen.close();
                            let coords = [NormalizedCoord::from_bits(coord)];
                            let loc = LocationRef::new(&coords);
                            direct.reset();
                            outlines
                                .get(skrifa::GlyphId::from(glyph))
                                .unwrap()
                                .draw((Size::new(size), loc), &mut direct)
                                .unwrap();
                            direct.close();
                            tested += 1;
                            assert_eq!(pen.min, direct.min, "glyph {glyph} at {size} {weight}");
                            assert_eq!(pen.max, direct.max, "glyph {glyph} at {size} {weight}");
                            assert_eq!(pen.edges, direct.edges, "glyph {glyph} at {size} {weight}");
                        }
                    }
                }
            }

            total += tested;
        }
        assert!(total > 0);
    }
}
