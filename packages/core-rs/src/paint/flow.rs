//! Follow the song in logical order, but displace neighbours in visual order.
//! Build the ordering once, after shaping, bidi resolution and wrapping.
use super::{exit_fade, word_pulse, Affine, Frame, Phase, Pose};
use crate::layout::{LineLayout, Owner, SweepMap};
use crate::song::Line;
use crate::theme::Theme;

#[derive(Clone, Debug)]
pub(crate) struct Cell {
    draw: usize,
    part: usize,
    slot: usize,
    row: usize,
    y: f32,
    map: SweepMap,
    prepared: Option<crate::theme::WordPulse>,
    window: Option<(f32, f32)>,
}

pub(crate) fn cells(line: &Line, layout: &LineLayout, theme: &Theme) -> Vec<Cell> {
    let mut cells = Vec::new();
    let dynamic = &theme.numeric.pulse;
    if dynamic.fields.is_empty() && dynamic.timeline.is_none() && !theme.pulse.letter && !theme.animations.reflows() {
        return cells;
    }
    for (slot_index, slot) in layout.slots.iter().enumerate() {
        let Owner::Part(part) = slot.owner else { continue };
        let glyph = &slot.glyph;
        let mut window = None;
        let prepared = if dynamic.fields.is_empty() && dynamic.timeline.is_none() {
            None
        } else {
            let mut inputs = crate::formula::Inputs { line_ms: line.duration_s * 1000., ..Default::default() };
            super::part_durations(line, part, &mut inputs);
            let rect = layout.groups.get(line.parts[part].group).copied().unwrap_or(slot.rect);
            inputs.letter = super::letter_inputs(
                layout.effects.get(part).unwrap_or(theme),
                &inputs,
                glyph.letter.unwrap_or(0),
                glyph.rect,
                &layout.parts[part],
                rect,
            );
            window = dynamic.timeline.as_ref().and_then(|p| p.window()?.resolve(&inputs));
            Some(dynamic.prepared(theme.pulse, &inputs))
        };
        cells.push(Cell {
            prepared,
            window,
            slot: slot_index,
            draw: cells.len(),
            part,
            row: line.parts[part].row,
            y: slot.rect.y,
            map: glyph.sweep,
        });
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
    spacing: f32,
    shift: f32,
    scale: f32,
}

impl Change {
    pub fn transform(self) -> Affine {
        Affine { sx: self.scale, sy: 1., tx: self.shift, ty: 0. }
    }
}

pub(super) fn sample(
    frame: &Frame<'_>,
    layout: &LineLayout,
    letters: &mut Vec<Pose>,
    advance: Option<crate::animation::AdvanceTrack<'_>>,
) -> Vec<Change> {
    let (line, theme, phase, moment) = (frame.line, frame.theme, frame.phase, frame.moment);
    let reflow =
        frame.line_pose.width != 0. || frame.line_pose.spacing != [0.; 2] || frame.live && theme.animations.reflows();
    if reflow && frame.live && advance.is_none() && !theme.animations.letter.is_empty() {
        letters.resize(layout.flow.len(), Pose::REST);
    }
    let (time, fade) = match phase {
        Phase::Live => (moment.lyric, 1.),
        Phase::Exiting { lyric_s, since_ms } => (lyric_s, 1. - exit_fade(since_ms, moment, theme)),
        Phase::Idle if reflow => (moment.lyric, 0.),
        Phase::Idle => return Vec::new(),
    };
    let mut changes = vec![Change::default(); layout.flow.len()];
    let dynamic = &theme.numeric.pulse;
    let live = dynamic.live();
    let has_pulse = theme.pulse.weight != 0. || theme.pulse.width != 0. || !dynamic.fields.is_empty();
    for row in layout.flow.chunk_by(|a, b| a.row == b.row && (a.y - b.y).abs() < 0.5) {
        for cell in row {
            let part = &line.parts[cell.part];
            let group = &line.groups[part.group];
            let change = &mut changes[cell.draw];
            let elapsed = time - part.start_s;
            if has_pulse {
                let mut pulse = cell.prepared.unwrap_or(theme.pulse);
                let mut progress = cell.window.map(|(start, duration)| (elapsed * 1000. - start) / duration);
                if live {
                    let mut clock = super::part_clock(line, cell.part, theme, moment, frame.weight);
                    let slot = &layout.slots[cell.slot];
                    let rect = layout.groups.get(part.group).copied().unwrap_or(slot.rect);
                    clock.inputs.letter = super::letter_inputs(
                        frame.part_themes.get(cell.part).or_else(|| layout.effects.get(cell.part)).unwrap_or(theme),
                        &clock.inputs,
                        slot.glyph.letter.unwrap_or(0),
                        slot.glyph.rect,
                        &layout.parts[cell.part],
                        rect,
                    );
                    clock.inputs.cues = crate::formula::Inputs::channels(clock.expression, clock.inputs.part);
                    pulse = dynamic.update(pulse, &clock.inputs);
                    if let Some(program) = &dynamic.timeline {
                        progress = program.eval(&clock.inputs);
                    }
                }
                if let Some(progress) = progress {
                    pulse.start = 0.;
                    let length = pulse.attack_s + pulse.hold_s + pulse.settle_s;
                    change.share = pulse.share(progress * length, pulse.attack_s) * fade;
                    change.extra = pulse.width * change.share;
                } else if group.joining {
                    // One connected shape. Move it as a unit if a neighbour expands.
                    change.share = word_pulse(line, group, phase, moment, theme);
                } else if pulse.letter {
                    change.share = pulse.cluster(elapsed, part.duration_s, cell.map.a, cell.map.w) * fade;
                    change.extra = pulse.width * change.share;
                } else {
                    let first = &line.parts[group.parts[0]];
                    let last = &line.parts[*group.parts.last().unwrap()];
                    change.share = pulse.share(time - first.start_s, last.end_s() - first.start_s) * fade;
                    if cell.prepared.is_some() {
                        change.extra = pulse.width * change.share;
                    }
                }
                change.share *= pulse.weight;
            }
            if reflow && !group.joining {
                let slot = &layout.slots[cell.slot];
                let style = &layout.parts[cell.part];
                let mut width = frame.line_pose.width;
                let mut spacing = frame.line_pose.spacing;
                let mut apply = |pose: &Pose| {
                    width += pose.width;
                    spacing[0] += pose.spacing[0];
                    spacing[1] += pose.spacing[1];
                };
                if let Some((part, word, _)) = frame.poses.get(cell.part) {
                    apply(word);
                    apply(part);
                }
                if let Some(letter) = letters.get_mut(cell.draw) {
                    let rect = layout.groups.get(part.group).copied().unwrap_or(slot.rect);
                    *letter = frame.letter(cell.part, &slot.glyph, style, rect, &layout.timings);
                    apply(letter);
                } else if let (Some(track), Some(i)) = (&advance, slot.glyph.letter) {
                    if let Some(timing) = layout.timings.get(style.timing_base + i as usize) {
                        let [delta, stretch] = track.sample(*timing, elapsed * 1000.);
                        change.share += delta;
                        width += stretch;
                    }
                }
                change.extra = (change.extra + width).clamp(-0.95, 8.);
                change.spacing = (spacing[0] + spacing[1] * style.em).clamp(-style.em, style.em * 8.);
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
        if cell.draw != row.last().unwrap().draw {
            sum += c.spacing;
        }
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
        let cell = |draw, x0| Cell {
            prepared: None,
            window: None,
            slot: 0,
            draw,
            part: 0,
            row: 0,
            y: 0.,
            map: SweepMap { x0, x1: x0 + 10., ..Default::default() },
        };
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
