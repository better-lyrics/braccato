//! The records of one mask submission. `shaders/glyphs.wgsl` describes them.
use super::{Batch, MaskEdit};
use foldhash::HashMap;

/// It holds nothing between submissions, so nothing on the GPU can go stale.
#[derive(Default)]
pub(crate) struct Geometry {
    pub(crate) pending: Vec<[u32; 4]>,
    /// Where each shape starts, which all lines share.
    shapes: HashMap<u64, u32>,
}

impl Geometry {
    /// Bytes to combine in one submission. One larger line still fits.
    pub(crate) const CAPACITY: usize = 4 * 1024 * 1024;
    /// The channel of an instance which only erases.
    const CLEAR: u32 = 5;

    pub(crate) fn fits(&self, batch: &Batch, edits: usize) -> bool {
        (self.pending.len() + batch.size() + batch.len() + edits + 1) * size_of::<[u32; 4]>() <= Self::CAPACITY
    }

    /// Starts over once everything is submitted, or lost.
    pub(crate) fn clear(&mut self) {
        // Hold on to what an animated frame needs, not to a whole page of text.
        const KEEP: usize = 256 * 1024 / size_of::<[u32; 4]>();
        self.pending.clear();
        self.pending.shrink_to(KEEP);
        self.shapes.clear();
    }

    pub(crate) fn append(
        &mut self,
        batch: &Batch,
        at: (u32, u32),
        page: (u32, u32),
        edits: &[MaskEdit],
    ) -> std::ops::Range<u32> {
        let Self { pending, shapes } = self;
        if pending.is_empty() {
            pending.push([page.0 | page.1 << 16, 0, 0, 0]);
        }
        // The shader fetches instance i at record i.
        let start = pending.len();
        for edit in edits.iter().filter(|edit| edit.clear) {
            let [x, y, w, h] = edit.rect;
            pending.push([(at.0 + x) | (at.1 + y) << 16, w | h << 16, 0, Self::CLEAR]);
        }
        let first = pending.len();
        for glyph in batch.glyphs() {
            let [x, y, w, h] = glyph.rect;
            pending.push([(at.0 + x) | (at.1 + y) << 16, w | h << 16, 0, glyph.info]);
        }
        let end = pending.len();
        for (i, glyph) in (first..).zip(batch.glyphs()) {
            pending[i][2] = *shapes.entry(glyph.shape).or_insert_with(|| {
                let at = pending.len() as u32;
                pending.extend_from_slice(glyph.records);
                at
            });
        }
        start as u32..end as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raster::native::test_batch;

    #[test]
    fn lines_of_one_submission_find_their_own_records() {
        let clear = |clear| [MaskEdit { rect: [1, 2, 3, 4], clear }];
        let mut geometry = Geometry::default();
        test_batch(|batch| {
            let count = batch.size();
            let [a, b] = [((10, 20), true), ((30, 40), false)]
                .map(|(at, edit)| geometry.append(batch, at, (1200, 1024), &clear(edit)));
            assert_eq!((a, b), (1..4, 4 + count as u32..6 + count as u32));
            let records = &geometry.pending;
            // The second line needs nothing the first one does not have.
            assert_eq!(records.len(), 1 + 3 + count + 2);
            assert_eq!(records[0], [1200 | 1024 << 16, 0, 0, 0]);
            assert_eq!(records[1], [11 | 22 << 16, 3 | 4 << 16, 0, 5]);
            let glyphs: Vec<_> = batch.glyphs().collect();
            for (first, at) in [(2, (10, 20)), (4 + count, (30, 40))] {
                for (record, glyph) in records[first..].iter().zip(&glyphs) {
                    let [x, y, w, h] = glyph.rect;
                    assert_eq!(record[..2], [(at.0 + x) | (at.1 + y) << 16, w | h << 16]);
                    assert_eq!(record[3], glyph.info);
                    assert_eq!(records[record[2] as usize..][..glyph.records.len()], *glyph.records);
                }
            }
            // The clearing instance is counted whether or not it is needed.
            let next = count + glyphs.len() + 1;
            geometry.pending.resize(Geometry::CAPACITY / 16 - next - 1, [0; 4]);
            assert!(geometry.fits(batch, 1));
            geometry.pending.push([0; 4]);
            assert!(!geometry.fits(batch, 1));
            geometry.clear();
            assert!(geometry.pending.is_empty() && geometry.pending.capacity() < Geometry::CAPACITY / 16);
            geometry.append(batch, (0, 0), (1024, 1024), &[]);
            assert_eq!(geometry.pending.len(), 1 + 2 + count);
        });
    }
}
