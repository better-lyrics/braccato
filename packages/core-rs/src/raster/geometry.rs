//! The records of one mask submission. `shaders/glyphs.wgsl` describes them.
use super::{Batch, MaskEdit};

/// It holds nothing between submissions, so nothing on the GPU can go stale.
#[derive(Default)]
pub(crate) struct Geometry {
    pub(crate) pending: Vec<[u32; 4]>,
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
    }

    pub(crate) fn append(
        &mut self,
        batch: &Batch,
        at: (u32, u32),
        page: (u32, u32),
        edits: &[MaskEdit],
    ) -> std::ops::Range<u32> {
        if self.pending.is_empty() {
            self.pending.push([page.0 | page.1 << 16, 0, 0, 0]);
        }
        // The shader fetches instance i at record i.
        let start = self.pending.len();
        for edit in edits.iter().filter(|edit| edit.clear) {
            let [x, y, w, h] = edit.rect;
            self.pending.push([(at.0 + x) | (at.1 + y) << 16, w | h << 16, 0, Self::CLEAR]);
        }
        let first = self.pending.len();
        for glyph in batch.glyphs() {
            let [x, y, w, h] = glyph.rect;
            self.pending.push([(at.0 + x) | (at.1 + y) << 16, w | h << 16, glyph.records, glyph.info]);
        }
        let end = self.pending.len();
        for [_, _, records, _] in &mut self.pending[first..] {
            *records += end as u32;
        }
        for part in batch.parts {
            self.pending.extend_from_slice(&batch.records[part.start as usize..part.end as usize]);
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
            assert_eq!(batch.parts.len(), 2);
            let [a, b] = [((10, 20), true), ((30, 40), false)]
                .map(|(at, edit)| geometry.append(batch, at, (1200, 1024), &clear(edit)));
            assert_eq!((a, b), (1..4, 4 + count as u32..6 + count as u32));
            let records = &geometry.pending;
            assert_eq!(records.len(), 1 + 3 + count + 2 + count);
            assert_eq!(records[0], [1200 | 1024 << 16, 0, 0, 0]);
            assert_eq!(records[1], [11 | 22 << 16, 3 | 4 << 16, 0, 5]);
            let glyphs: Vec<_> = batch.glyphs().collect();
            for (first, at) in [(2, (10, 20)), (4 + count, (30, 40))] {
                for (record, glyph) in records[first..].iter().zip(&glyphs) {
                    let [x, y, w, h] = glyph.rect;
                    assert_eq!(record[..2], [(at.0 + x) | (at.1 + y) << 16, w | h << 16]);
                    assert_eq!(record[3], glyph.info);
                    // The records of each outline follow those of the glyphs.
                    let outline = &records[record[2] as usize..][..4];
                    assert_eq!(outline, &batch.records[glyph.records as usize..][..4]);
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
        });
    }
}
