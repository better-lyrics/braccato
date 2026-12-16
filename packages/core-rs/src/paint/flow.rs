//! Follow the song in logical order, but displace neighbours in visual order.
//! Build the ordering once, after shaping, bidi resolution and wrapping.
use super::{exit_fade, word_pulse, Affine, Moment, Phase};
use crate::layout::{Ink, LineLayout, Owner, SweepMap};
use crate::song::Line;
use crate::theme::Theme;

#[derive(Clone, Debug)]
pub(crate) struct Cell {
    draw: usize,
    part: usize,
    row: usize,
    y: f32,
    map: SweepMap,
}

pub(crate) fn cells(line: &Line, layout: &LineLayout, theme: &Theme) -> Vec<Cell> {
    let mut cells = Vec::new();
    if !theme.pulse.letter {
        return cells;
    }
    for slot in &layout.slots {
        let Owner::Part(part) = slot.owner else { continue };
        if matches!(slot.ink, Ink::Shadow(..)) {
            continue;
        }
        for glyph in &slot.glyphs {
            cells.push(Cell { draw: cells.len(), part, row: line.parts[part].row, y: slot.rect.y, map: glyph.sweep });
        }
    }
    cells.sort_unstable_by(|a, b| a.row.cmp(&b.row).then(a.y.total_cmp(&b.y)));
    for row in cells.chunk_by_mut(|a, b| a.row == b.row && (a.y - b.y).abs() < 0.5) {
        row.sort_unstable_by(|a, b| a.map.x0.total_cmp(&b.map.x0));
    }
    cells
}

#[derive(Clone, Copy, Default)]
pub(super) struct Change {
    pub share: f32,
    extra: f32,
    shift: f32,
    scale: f32,
}

impl Change {
    pub fn transform(self) -> Affine {
        Affine { sx: self.scale, sy: 1., tx: self.shift, ty: 0. }
    }
}

pub(super) fn sample(line: &Line, layout: &LineLayout, theme: &Theme, phase: Phase, moment: Moment) -> Vec<Change> {
    let (time, fade) = match phase {
        Phase::Live => (moment.lyric, 1.),
        Phase::Exiting { lyric_s, since_ms } => (lyric_s, 1. - exit_fade(since_ms, moment, theme)),
        Phase::Idle => return Vec::new(),
    };
    let mut changes = vec![Change::default(); layout.flow.len()];
    for row in layout.flow.chunk_by(|a, b| a.row == b.row && (a.y - b.y).abs() < 0.5) {
        for cell in row {
            let part = &line.parts[cell.part];
            let group = &line.groups[part.group];
            let change = &mut changes[cell.draw];
            if group.joining {
                // One connected shape. Move it as a unit if a neighbour expands.
                change.share = word_pulse(line, group, phase, moment, theme);
            } else {
                change.share = theme.pulse.cluster(time - part.start_s, part.duration_s, cell.map.a, cell.map.w) * fade;
                change.extra = theme.pulse.width * change.share;
            }
        }
        place(row, &mut changes, layout.geometry.width, layout.geometry.origin_x);
    }
    changes
}

// Move each cell by the extra advances before it. Only a full row needs
// compression, and the alignment edge (or centre) stays put throughout.
fn place(row: &[Cell], changes: &mut [Change], width: f32, origin: f32) {
    let left = row[0].map.x0;
    let right = row.last().unwrap().map.x1;
    let mut sum = 0.;
    for cell in row {
        let c = &mut changes[cell.draw];
        c.shift = sum - cell.map.x0 * c.extra;
        sum += (cell.map.x1 - cell.map.x0) * c.extra;
    }
    let anchor = if origin <= 0. {
        0.
    } else if origin >= width {
        1.
    } else {
        0.5
    };
    let pivot = left + (right - left) * anchor;
    let room = if anchor == 0. {
        width - right
    } else if anchor == 1. {
        left
    } else {
        2. * left.min(width - right)
    };
    let span = (right - left).max(0.);
    let fit = if sum > room.max(0.) { (span + room.max(0.)) / (span + sum) } else { 1. };
    for cell in row {
        let c = &mut changes[cell.draw];
        c.scale = fit * (1. + c.extra);
        c.shift = fit * (c.shift - sum * anchor) + (1. - fit) * pivot;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expansion_follows_visual_order_and_fits_without_rewrapping() {
        let cell =
            |draw, x0| Cell { draw, part: 0, row: 0, y: 0., map: SweepMap { x0, x1: x0 + 10., ..Default::default() } };
        for (width, origin, left, expected) in
            [(30., 0., 0., 12.), (30., 30., 10., 20.), (30., 15., 5., 16.), (20., 0., 0., 12. * 20. / 22.)]
        {
            let row = [cell(1, left), cell(0, left + 10.)];
            let mut changes = [Change::default(); 2];
            changes[1].extra = 0.2;
            place(&row, &mut changes, width, origin);
            let x = |i: usize| changes[i].scale * (left + 10.) + changes[i].shift;
            assert!((x(0) - expected).abs() < 0.001 && (x(1) - x(0)).abs() < 0.001);
            assert!(changes[0].scale * (left + 20.) + changes[0].shift <= width + 0.001);
        }
    }
}
