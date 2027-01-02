//! Cuts the lines of an outline into the rows of its mask, as `glyphs.wgsl`
//! reads them.
#[cfg(test)]
use super::Record;
use super::{Records, Span};
use wide::{f32x4, i32x4, u32x4};

/// log2 of the horizontal steps the shader sees in one pixel. Wider masks have
/// fewer of them, since two positions share a word.
pub(super) fn bits(width: u32) -> u32 {
    (15 - (width | 1).ilog2()).min(9)
}

/// The points of an outline, in pixels to the right of its mask's left edge
/// and below its top.
#[derive(Default)]
pub(super) struct Points {
    x: Vec<f32>,
    y: Vec<f32>,
    len: usize,
    /// Where each contour starts.
    starts: Vec<usize>,
}

impl Points {
    /// Lines in one curve, at most.
    pub(super) const LINES: usize = 64;

    pub(super) fn clear(&mut self) {
        self.len = 0;
        self.starts.clear();
    }

    /// Starts a contour. It has to end where it starts.
    #[inline(always)]
    pub(super) fn start(&mut self, to: [f32; 2]) {
        self.starts.push(self.len);
        self.line(to);
    }

    #[inline(always)]
    pub(super) fn line(&mut self, [x, y]: [f32; 2]) {
        self.reserve();
        (self.x[self.len], self.y[self.len]) = (x, y);
        self.len += 1;
    }

    /// Adds `lines` lines along a + t (along + t bend), which ends at `to`.
    /// Each vector has a point's coordinates twice.
    #[inline(always)]
    pub(super) fn curve(&mut self, a: f32x4, along: f32x4, bend: f32x4, lines: usize, [x, y]: [f32; 2]) {
        const PARTS: [f32; Points::LINES + 1] = {
            let mut parts = [1.; Points::LINES + 1];
            let mut n = 1;
            while n < parts.len() {
                parts[n] = 1. / n as f32;
                n += 1;
            }
            parts
        };
        self.reserve();
        let part = f32x4::splat(PARTS[lines]);
        let mut t = part * f32x4::from_array([1., 1., 2., 2.]);
        let [xs, ys] = [&mut self.x, &mut self.y].map(|v| &mut v[self.len..][..Self::LINES + 2]);
        let mut i = 0;
        // Two points at a time, whether or not both are needed.
        while i + 1 < lines {
            let p = (a + (along + bend * t) * t).shuffle_consts::<0, 2, 1, 3>();
            let [x, y] = bytemuck::cast::<_, [[f32; 2]; 2]>(p);
            xs[i..i + 2].copy_from_slice(&x);
            ys[i..i + 2].copy_from_slice(&y);
            t += part + part;
            i += 2;
        }
        (xs[lines - 1], ys[lines - 1]) = (x, y);
        self.len += lines;
    }

    /// Room for one more curve, and for reading three points past the last.
    #[inline(always)]
    fn reserve(&mut self) {
        if self.len + Self::LINES + 4 > self.x.len() {
            self.grow();
        }
    }

    #[cold]
    #[inline(never)]
    fn grow(&mut self) {
        let size = 2 * (self.len + Self::LINES + 4);
        self.x.resize(size, 0.);
        self.y.resize(size, 0.);
    }
}

/// Collects the lines through each row.
#[derive(Default)]
pub(super) struct Rows {
    lines: Vec<Four>,
    /// How many more lines a row has than the one above, then where the row's
    /// next one belongs.
    rows: Vec<i32>,
}

/// Half a record.
type Line = [u32; 2];

/// Four lines, from their upper to their lower ends, whichever came first.
struct Four {
    /// The rows of both ends. The first one is negative if there is no line.
    first: [i32; 4],
    last: [i32; 4],
    /// The parts in these rows.
    above: [Line; 4],
    below: [Line; 4],
    /// Where the line would be at the top of the mask, and on from there.
    x: [f32; 4],
    slope: [f32; 4],
    height: [f32; 4],
}

impl Rows {
    /// Appends where the lines of each row start and end, two rows a record,
    /// then the lines, also in pairs. None if they do not fit.
    pub(super) fn trace(
        &mut self,
        points: &Points,
        (width, height): (u32, u32),
        storage: &mut Records,
    ) -> Option<Span> {
        let height = height as usize;
        self.lines.clear();
        let ends = points.starts.iter().skip(1).copied().chain([points.len]);
        for (&start, end) in points.starts.iter().zip(ends) {
            self.walk(&points.x[start..end + 3], &points.y[start..end + 3], (1 << bits(width)) as f32);
        }
        self.rows.clear();
        self.rows.resize(height + 1, 0);
        let mut parts = 0;
        for four in &self.lines {
            for (&first, &last) in four.first.iter().zip(&four.last) {
                if first >= 0 {
                    self.rows[first as usize] += 1;
                    self.rows[last as usize + 1] -= 1;
                    parts += last - first + 1;
                }
            }
        }
        // One more row, which stays empty.
        let head = height / 2 + 1;
        let size = head + (parts as usize + height) / 2;
        let records = storage.allocate(size)?;
        let start = records.len();
        records.resize(start + size, [0; 4]);
        let (rows, lines) = records[start..].split_at_mut(head);
        let [rows, lines] = [rows, lines].map(|records| records.as_flattened_mut().as_chunks_mut::<2>().0);
        let (mut end, mut count) = (head as i32, 0);
        for (row, next) in rows.iter_mut().zip(&mut self.rows) {
            count += *next;
            *next = 2 * (end - head as i32);
            let first = end;
            end += (count + 1) >> 1;
            *row = [first as u32, end as u32];
        }
        self.place(lines);
        records.truncate(start + end as usize);
        storage.len += end as usize;
        Some(Span { chunk: storage.current as u32, start: start as u32, end: start as u32 + end as u32 })
    }

    /// Four lines at a time. The last three points belong to other contours.
    fn walk(&mut self, x: &[f32], y: &[f32], steps: f32) {
        let count = x.len() - 4;
        self.lines.reserve(count / 4 + 1);
        let steps = f32x4::splat(steps);
        for i in (0..count).step_by(4) {
            let [x, y] = [x, y].map(|v| {
                let v: &[f32; 5] = v[i..].first_chunk().unwrap();
                [0, 1].map(|at| f32x4::from_array(*v[at..].first_chunk().unwrap()))
            });
            let (top, bottom) = (y[0].fast_min(y[1]), y[0].fast_max(y[1]));
            let one = f32x4::splat(1.);
            // The rows it starts and ends in, and the edges between them.
            let (first, last) = (top.floor(), bottom.ceil() - one);
            let (a, b) = ((first + one).fast_min(bottom) - top, last.fast_max(top) - top);
            let [from, to] = x.map(|x| x * steps);
            let slope = (to - from) / (y[1] - y[0]);
            let down = y[0].simd_lt(y[1]);
            let (upper, lower) = (down.bitselect(from, to), down.bitselect(to, from));
            let sign = down.bitselect(steps, -steps);
            let above = convert(upper, upper + a * slope, a * sign);
            let below = convert(upper + b * slope, lower, (bottom - top - b) * sign);
            // Horizontal lines cover nothing, nor does what is past the end.
            let left = i32x4::splat((count - i) as i32 - 1);
            let none = bytemuck::cast::<_, i32x4>(top.simd_eq(bottom)) | i32x4::from_array([0, 1, 2, 3]).simd_gt(left);
            let (first, last) = (whole(first), whole(last));
            self.lines.push(Four {
                first: (first | none).to_array(),
                last: last.to_array(),
                above,
                below,
                x: (upper - top * slope).to_array(),
                slope: slope.to_array(),
                height: sign.to_array(),
            });
        }
    }

    fn place(&mut self, lines: &mut [Line]) {
        for four in &self.lines {
            for i in 0..4 {
                let (first, last) = (four.first[i], four.last[i]);
                if first < 0 {
                    continue;
                }
                let rows = &mut self.rows[first as usize..=last as usize];
                let mut put = |next: &mut i32, line: Line| {
                    lines[*next as usize] = line;
                    *next += 1;
                };
                put(&mut rows[0], four.above[i]);
                let [_, between @ .., end] = rows else { continue };
                put(end, four.below[i]);
                if between.is_empty() {
                    continue;
                }
                let [x, slope, height] = [four.x[i], four.slope[i], four.height[i]].map(f32x4::splat);
                let mut row = f32x4::splat(first as f32) + f32x4::from_array([1., 2., 3., 4.]);
                for rows in between.chunks_mut(4) {
                    // Adding up slopes instead would add up their rounding.
                    let from = x + slope * row;
                    let parts = convert(from, from + slope, height);
                    rows.iter_mut().zip(&parts).for_each(|(next, part)| put(next, *part));
                    row += f32x4::splat(4.);
                }
            }
        }
    }
}

/// Floats this large have no fraction, so adding it to a small one rounds that.
const LARGE: f32 = (1 << 23) as f32;

/// The integers for four small floats without fractions.
#[inline(always)]
fn whole(v: f32x4) -> i32x4 {
    bytemuck::cast::<_, i32x4>(v + f32x4::splat(LARGE)) - i32x4::splat(LARGE.to_bits() as i32)
}

/// Both ends of each line in one word, the left one first, and the height of
/// the line for each pixel between them.
#[inline(always)]
fn convert(from: f32x4, to: f32x4, height: f32x4) -> [Line; 4] {
    // Room for both ends to move left.
    const ZERO: f32 = LARGE + 2.;
    // Rounding the second end makes up for the first one, so that the
    // middle of the line, and with it the area beside it, hardly moves.
    let a = from + f32x4::splat(ZERO);
    let b = from + to + (f32x4::splat(2. * ZERO) - a);
    let (left, right) = (a.fast_min(b), a.fast_max(b));
    // Even an upright line needs some width to state its height for. It gets
    // one more step on each side: 0xffff takes one from the left end, which is
    // never zero, and carries one into the right end.
    let width = right - left;
    let upright = width.simd_lt(f32x4::splat(2.));
    let height = height / (width + (upright & f32x4::splat(2.)));
    let more: u32x4 = bytemuck::cast::<_, u32x4>(upright) >> 16_u32;
    let [left, right, more]: [i32x4; 3] = [bytemuck::cast(left), bytemuck::cast(right), bytemuck::cast(more)];
    // The upper bits of the right end are shifted out.
    let ends = left - i32x4::splat(LARGE.to_bits() as i32) + (right << 16_i32) + more;
    let ([a, b, c, d], [e, f, g, h]) = (ends.to_array(), bytemuck::cast::<_, [i32; 4]>(height));
    bytemuck::cast([i32x4::from_array([a, e, b, f]), i32x4::from_array([c, g, d, h])])
}

/// The mask the shader draws, which starts `shift` pixels to the right of the
/// outline's left edge.
#[cfg(test)]
pub(super) fn coverage(records: &[Record], bits: u32, shift: f32, (width, height): (u32, u32)) -> Vec<u8> {
    let step = 1. / (1 << bits) as f32;
    let mut mask = Vec::new();
    for row in 0..height as usize {
        let &[first, end] = &records[row / 2][row % 2 * 2..][..2] else { unreachable!() };
        for pixel in 0..width {
            let right = (pixel + 1) as f32 + shift + 2. * step;
            let mut area = 0.;
            for &[ends, height] in records[first as usize..end as usize].as_flattened().as_chunks::<2>().0 {
                let covered = [ends & 0xffff, ends >> 16].map(|x| {
                    let reach = right - x as f32 * step;
                    let inside = reach.clamp(0., 1.);
                    inside * (reach - 0.5 * inside)
                });
                area += (covered[0] - covered[1]) * f32::from_bits(height);
            }
            mask.push((area.abs().min(1.) * 255.).round() as u8);
        }
    }
    mask
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trace(width: u32, height: u32, contours: &[&[(f32, f32)]]) -> (Vec<Record>, Vec<u8>) {
        let (mut points, mut records) = (Points::default(), Records::default());
        for contour in contours {
            points.start(contour[0].into());
            contour[1..].iter().for_each(|&point| points.line(point.into()));
            points.line(contour[0].into());
        }
        let span = Rows::default().trace(&points, (width, height), &mut records).unwrap();
        let records = records.get(span).to_vec();
        let mask = coverage(&records, bits(width), 0., (width, height));
        (records, mask)
    }

    #[test]
    fn rows_list_the_lines_of_every_contour_which_cross_them() {
        let square = |x| [(x, 0.5), (x, 3.), (x + 4., 3.), (x + 4., 0.5)];
        let (records, mask) = trace(15, 3, &[&square(0.25), &square(10.25)]);
        // The sides of both boxes in every row, and nothing in the spare one.
        assert_eq!(records[..2], [[2, 4, 4, 6], [6, 8, 8, 8]]);
        let side = |x: u32| (x * 512 + 129) | (x * 512 + 131) << 16;
        let sides = |x, height: f32| [side(x), (height * 256.).to_bits(), side(x + 4), (height * -256.).to_bits()];
        assert_eq!(records[2..4], [sides(0, 0.5), sides(10, 0.5)]);
        assert_eq!(records[4..6], [sides(0, 1.), sides(10, 1.)]);
        assert_eq!(records[4..6], records[6..]);
        for (y, cover) in [(0, 0.125), (1, 0.25), (2, 0.25)] {
            for (x, quarters) in [(0, 3), (1, 4), (3, 4), (4, 1), (5, 0), (9, 0), (10, 3), (13, 4), (14, 1)] {
                assert_eq!(mask[y * 15 + x], (quarters as f32 * cover * 255.).round() as u8);
            }
        }
    }

    #[test]
    fn lines_may_touch_or_cross_the_edges_of_rows() {
        // Down to the middle row, which it leaves after two more points.
        let shape = [(1., 0.), (1., 1.25), (2., 1.5), (3., 1.75), (3., 3.), (9., 3.), (9., 0.)];
        let (records, mask) = trace(10, 3, &[&shape]);
        assert_eq!(records[..2], [[2, 3, 3, 6], [6, 7, 7, 7]]);
        // The fifth line leaves half of its record empty.
        assert_eq!(records[5][2..], [0; 2]);
        assert_eq!(mask[10..20], [0, 96, 159, 255, 255, 255, 255, 255, 255, 0]);
        // One diagonal through every row: half of each pixel on it.
        let (records, mask) = trace(10, 10, &[&[(0., 0.), (0., 10.), (10., 10.)]]);
        assert_eq!(records.len(), 6 + 10);
        for (i, cover) in mask.iter().enumerate() {
            let want = [255u8, 128, 0][((i % 10).cmp(&(i / 10)) as i8 + 1) as usize];
            assert!(cover.abs_diff(want) <= 1, "{cover} for {want} at {i}");
        }
    }

    #[test]
    fn upright_lines_keep_to_their_side_of_the_mask() {
        for x in [0., 1. / 512., 0.5, 7. - 1. / 512., 7.] {
            let (_, mask) = trace(7, 1, &[&[(x, 0.), (x, 1.), (7., 1.), (7., 0.)]]);
            for (pixel, cover) in mask.iter().enumerate() {
                let want = (pixel as f32 + 1. - x).clamp(0., 1.) * 255.;
                assert!((f32::from(*cover) - want).abs() <= 1., "{cover} for {want} from {x}");
            }
        }
    }

    #[test]
    fn wide_masks_keep_the_area_of_thin_strokes() {
        // Both sides of a stroke within a pixel, between the shader's steps.
        for i in 0..200 {
            let (x, lean, thick) = (700. + i as f32 * 5. / 512., (i % 7) as f32 / 256., (i % 11 + 1) as f32 / 64.);
            let stroke = [(x, 0.), (x + lean, 1.), (x + lean + thick, 1.), (x + thick, 0.)];
            let (_, mask) = trace(1023, 1, &[&stroke]);
            for (pixel, cover) in mask.iter().enumerate().skip(698).take(6) {
                let right = |x: f32| (pixel as f32 + 1. - x).clamp(0., 1.);
                let part = |y: f32| right(x + lean * y) - right(x + thick + lean * y);
                let want = (0..64).map(|y| part((y as f32 + 0.5) / 64.)).sum::<f32>() / 64. * 255.;
                // A step is 4/255 of a pixel here.
                assert!((f32::from(*cover) - want).abs() <= 3., "{cover} for {want} at {pixel} from {x}");
            }
        }
    }

    #[test]
    fn long_lines_stay_where_they_are() {
        // This far right, a slope added up row by row always rounds one way.
        let lean = 0.9995;
        let (_, mask) = trace(920, 1000, &[&[(0., 0.), (0., 1000.), (900.5, 1000.), (900.5 + lean, 0.)]]);
        for (row, mask) in mask.chunks(920).enumerate() {
            let side = 900.5 + lean * (1. - (row as f32 + 0.5) / 1000.);
            let got = 890. + mask[890..].iter().map(|&v| f32::from(v)).sum::<f32>() / 255.;
            assert!((got - side).abs() <= 2. / 255., "{got} for {side} in row {row}");
        }
    }

    #[test]
    fn a_row_may_have_many_lines() {
        let bars: Vec<_> =
            (0..500).map(|i| i as f32).map(|x| [(x, 0.), (x, 1.), (x + 0.5, 1.), (x + 0.5, 0.)]).collect();
        let bars: Vec<_> = bars.iter().map(|bar| &bar[..]).collect();
        let (records, mask) = trace(500, 1, &bars);
        assert_eq!(records.len(), 1 + 500);
        assert!(mask.iter().all(|cover| cover.abs_diff(128) <= 1), "{mask:?}");
    }
}
