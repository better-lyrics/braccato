//! Cuts the lines of an outline into the rows of its mask, as `glyphs.wgsl`
//! reads them.
use super::Record;

/// Steps in one pixel. Every 26.6 coordinate is a whole number of them.
pub(super) const ONE: i32 = 1 << BITS;
const BITS: u32 = 9;

/// log2 of the horizontal steps the shader sees in one pixel. Wider masks have
/// fewer of them, since two positions share a word.
pub(super) fn bits(width: u32) -> u32 {
    (15 - (width | 1).ilog2()).min(BITS)
}

/// Rounds a small positive number: the last bit of a float this large is one.
#[inline(always)]
fn round(v: f32) -> i32 {
    const LARGE: f32 = (1 << 23) as f32;
    (v + LARGE).to_bits() as i32 - LARGE.to_bits() as i32
}

/// The points of an outline, in steps to the right of its mask's left edge and
/// below its top.
#[derive(Default)]
pub(super) struct Points {
    x: Vec<i32>,
    y: Vec<i32>,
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
    #[inline]
    pub(super) fn start(&mut self, to: [i32; 2]) {
        self.starts.push(self.len);
        self.line(to);
    }

    #[inline]
    pub(super) fn line(&mut self, to: [i32; 2]) {
        self.reserve();
        self.end(1, to);
    }

    /// Adds `lines` lines along a + t (along + t bend), which ends at `to`.
    #[inline]
    pub(super) fn curve(&mut self, a: [i32; 2], along: [f32; 2], bend: [f32; 2], lines: usize, to: [i32; 2]) {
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
        let part = PARTS[lines];
        let a = a.map(|v| v as f32);
        let mut i = [1f32, 2., 3., 4.];
        let mut at = self.len;
        // Four points at a time, whether or not all of them are needed.
        while at + 1 < self.len + lines {
            let t = i.map(|i| i * part);
            let [x, y] = [0, 1].map(|k| t.map(|t| round(a[k] + (along[k] + bend[k] * t) * t)));
            self.x[at..at + 4].copy_from_slice(&x);
            self.y[at..at + 4].copy_from_slice(&y);
            i = i.map(|i| i + 4.);
            at += 4;
        }
        self.end(lines, to);
    }

    #[inline]
    fn reserve(&mut self) {
        if self.len + Self::LINES + 4 > self.x.len() {
            let size = 2 * (self.len + Self::LINES + 4);
            self.x.resize(size, 0);
            self.y.resize(size, 0);
        }
    }

    #[inline]
    fn end(&mut self, lines: usize, to: [i32; 2]) {
        self.len += lines;
        (self.x[self.len - 1], self.y[self.len - 1]) = (to[0], to[1]);
    }
}

/// Collects the lines through each row, up to `LINES` of them.
#[derive(Default)]
pub(super) struct Rows<const LINES: usize> {
    counts: Vec<u32>,
    blocks: Vec<Block<LINES>>,
}

/// Both ends of every line through one row, and how far down it goes there.
struct Block<const LINES: usize> {
    from: [i32; LINES],
    to: [i32; LINES],
    height: [i32; LINES],
}

/// Half a record.
type Line = [u32; 2];

/// How many lines one step converts.
const STEP: usize = 4;

impl<const LINES: usize> Rows<LINES> {
    /// Appends where the lines of each row start and end, two rows a record,
    /// then the lines, also in pairs. None if a row has too many.
    pub(super) fn trace(
        &mut self,
        points: &Points,
        (width, height): (u32, u32),
        records: &mut Vec<Record>,
    ) -> Option<()> {
        let height = height as usize;
        self.counts.clear();
        self.counts.resize(height, 0);
        if self.blocks.len() < height {
            self.blocks.resize_with(height, || Block { from: [0; LINES], to: [0; LINES], height: [0; LINES] });
        }
        let ends = points.starts.iter().skip(1).copied().chain([points.len]);
        for (&start, end) in points.starts.iter().zip(ends) {
            let (x, y) = (&points.x[start..end], &points.y[start..end]);
            for (&[from_x, to_x], &[from_y, to_y]) in x.array_windows().zip(y.array_windows()) {
                self.line([from_x, from_y], [to_x, to_y]);
            }
        }
        let (most, pairs) = self.counts.iter().fold((0, 0), |(most, pairs), &n| (most.max(n), pairs + n.div_ceil(2)));
        if most as usize > LINES {
            return None;
        }
        let start = records.len();
        // One more row, which stays empty.
        let mut end = height / 2 + 1;
        // Lines are converted in whole steps, the last one past its end.
        records.resize(start + end + pairs as usize + STEP / 2, [0; 4]);
        let (rows, lines) = records[start..].split_at_mut(end);
        let [rows, lines] = [rows, lines].map(|records| records.as_flattened_mut().as_chunks_mut::<2>().0);
        let shift = BITS - bits(width);
        let mut at = 0;
        for ((row, &count), block) in rows.iter_mut().zip(&self.counts).zip(&self.blocks) {
            let count = count as usize;
            let [from, to, heights] = [&block.from, &block.to, &block.height].map(|v| v.as_chunks::<STEP>().0);
            for (i, ((from, to), heights)) in from.iter().zip(to).zip(heights).take(count.div_ceil(STEP)).enumerate() {
                convert(from, to, heights, shift, lines[at + i * STEP..].first_chunk_mut().unwrap());
            }
            // The other half of an odd row's last record.
            lines[at + count] = [0; 2];
            let pairs = count.div_ceil(2);
            at += 2 * pairs;
            *row = [end as u32, (end + pairs) as u32];
            end += pairs;
        }
        records.truncate(start + end);
        Some(())
    }

    #[inline(always)]
    fn line(&mut self, from: [i32; 2], to: [i32; 2]) {
        let height = to[1] - from[1];
        // Horizontal lines cover nothing.
        if height == 0 {
            return;
        }
        // The rows it starts and ends in. One which only touches the edge
        // between two of them is in the row on its own side.
        let down = i32::from(height > 0);
        let mut row = (from[1] - 1 + down) >> BITS;
        let last = (to[1] - down) >> BITS;
        if row == last {
            return self.push(row, from[0], to[0], height);
        }
        let next = 2 * down - 1;
        let edge = (row + down) * ONE;
        let slope = (to[0] - from[0]) as f32 / height as f32;
        let first = from[0] as f32 + (edge - from[1]) as f32 * slope;
        let slope = slope * (next * ONE) as f32;
        let (mut x, mut i) = (round(first), 1.);
        self.push(row, from[0], x, edge - from[1]);
        row += next;
        while row != last {
            let end = round(first + i * slope);
            self.push(row, x, end, next * ONE);
            (x, i) = (end, i + 1.);
            row += next;
        }
        self.push(row, x, to[0], to[1] - (row + 1 - down) * ONE);
    }

    #[inline(always)]
    fn push(&mut self, row: i32, from: i32, to: i32, height: i32) {
        let row = row as usize;
        let (count, block) = (&mut self.counts[row], &mut self.blocks[row]);
        // Lines past the last overwrite others, and the outline is given up.
        let at = *count as usize % LINES;
        (block.from[at], block.to[at], block.height[at]) = (from, to, height);
        *count += 1;
    }
}

/// Both ends of a line in one word, the left one first, and the height of the
/// line for each pixel between them.
#[inline(always)]
fn convert(from: &[i32; STEP], to: &[i32; STEP], heights: &[i32; STEP], shift: u32, lines: &mut [Line; STEP]) {
    let half = (1 << shift) >> 1;
    let scale = 1. / (1 << shift) as f32;
    for i in 0..STEP {
        // Rounding the second end makes up for the first one, so that the
        // middle of the line, and with it the area beside it, hardly moves.
        let a = (from[i] + half) >> shift;
        let b = (from[i] + to[i] - (a << shift) + half) >> shift;
        let (left, right) = (a.min(b), a.max(b));
        // Even an upright line needs some width to state its height for.
        let upright = i32::from(right - left < 2);
        let (left, right) = ((left - upright).max(0), right + upright);
        let height = heights[i] as f32 * scale / (right - left) as f32;
        lines[i] = [(left | right << 16) as u32, height.to_bits()];
    }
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
            let mut area = 0.;
            for &[ends, height] in records[first as usize..end as usize].as_flattened().as_chunks::<2>().0 {
                let covered = [ends & 0xffff, ends >> 16].map(|x| {
                    let reach = (pixel + 1) as f32 + shift - x as f32 * step;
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

    fn trace<const LINES: usize>(
        width: u32,
        height: u32,
        contours: &[&[(f32, f32)]],
    ) -> Option<(Vec<Record>, Vec<u8>)> {
        let (mut points, mut records) = (Points::default(), Vec::new());
        let step = |(x, y): (f32, f32)| [x, y].map(|v| (v * ONE as f32) as i32);
        for contour in contours {
            points.start(step(contour[0]));
            contour[1..].iter().for_each(|&point| points.line(step(point)));
            points.line(step(contour[0]));
        }
        Rows::<LINES>::default().trace(&points, (width, height), &mut records)?;
        let mask = coverage(&records, bits(width), 0., (width, height));
        Some((records, mask))
    }

    #[test]
    fn rows_list_the_lines_of_every_contour_which_cross_them() {
        let square = |x| [(x, 0.5), (x, 3.), (x + 4., 3.), (x + 4., 0.5)];
        let (records, mask) = trace::<4>(15, 3, &[&square(0.25), &square(10.25)]).unwrap();
        // The sides of both boxes in every row, and nothing in the spare one.
        assert_eq!(records[..2], [[2, 4, 4, 6], [6, 8, 0, 0]]);
        let side = |x: u32| (x * 512 + 127) | (x * 512 + 129) << 16;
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
        let (records, mask) = trace::<8>(10, 3, &[&shape]).unwrap();
        assert_eq!(records[..2], [[2, 3, 3, 6], [6, 7, 0, 0]]);
        // The fifth line leaves half of its record empty.
        assert_eq!(records[5][2..], [0; 2]);
        assert_eq!(mask[10..20], [0, 96, 159, 255, 255, 255, 255, 255, 255, 0]);
        // One diagonal through every row: half of each pixel on it.
        let (records, mask) = trace::<8>(10, 10, &[&[(0., 0.), (0., 10.), (10., 10.)]]).unwrap();
        assert_eq!(records.len(), 6 + 10);
        for (i, cover) in mask.iter().enumerate() {
            let want = [255u8, 128, 0][((i % 10).cmp(&(i / 10)) as i8 + 1) as usize];
            assert!(cover.abs_diff(want) <= 1, "{cover} for {want} at {i}");
        }
    }

    #[test]
    fn upright_lines_keep_to_their_side_of_the_mask() {
        for x in [0., 1. / 512., 0.5, 7. - 1. / 512., 7.] {
            let (_, mask) = trace::<8>(7, 1, &[&[(x, 0.), (x, 1.), (7., 1.), (7., 0.)]]).unwrap();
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
            let (_, mask) = trace::<8>(1023, 1, &[&stroke]).unwrap();
            for (pixel, cover) in mask.iter().enumerate().skip(698).take(6) {
                let right = |x: f32| (pixel as f32 + 1. - x).clamp(0., 1.);
                let part = |y: f32| right(x + lean * y) - right(x + thick + lean * y);
                let want = (0..64).map(|y| part((y as f32 + 0.5) / 64.)).sum::<f32>() / 64. * 255.;
                assert!((f32::from(*cover) - want).abs() <= 2., "{cover} for {want} at {pixel} from {x}");
            }
        }
    }

    #[test]
    fn a_row_with_too_many_lines_gives_up() {
        let bars: Vec<_> = (0..5).map(|i| i as f32).map(|x| [(x, 0.), (x, 1.), (x + 0.5, 1.), (x + 0.5, 0.)]).collect();
        let bars: Vec<_> = bars.iter().map(|bar| &bar[..]).collect();
        assert!(trace::<8>(5, 1, &bars).is_none());
        let (_, mask) = trace::<12>(5, 1, &bars).unwrap();
        assert!(mask.iter().all(|cover| cover.abs_diff(128) <= 1), "{mask:?}");
    }
}
