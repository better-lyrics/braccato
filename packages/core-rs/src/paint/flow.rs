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

impl Cell {
    pub(super) fn pulse_end(&self, line: &Line, theme: &Theme) -> f32 {
        let part = &line.parts[self.part];
        let pulse = self.prepared.unwrap_or(theme.pulse);
        if let Some((start, span)) = self.window {
            return part.start_s + (start + span) * 0.001;
        }
        let group = &line.groups[part.group];
        let release = if pulse.letter && !group.joining {
            let span = part.duration_s * (1. - pulse.start);
            part.start_s + part.duration_s * pulse.start + span * self.map.a + (span * self.map.w).max(pulse.attack_s)
        } else {
            line.parts[*group.parts.last().unwrap()].end_s()
        };
        release + pulse.hold_s + pulse.settle_s
    }
}

impl Cell {
    /// Its part, and the lyric seconds its pulse moves the row over.
    pub(super) fn pulse_span(&self, line: &Line, theme: &Theme) -> (usize, (f32, f32)) {
        let part = &line.parts[self.part];
        let mut end = self.pulse_end(line, theme);
        if let Some((start, _)) = self.window {
            let start = part.start_s + start * 0.001;
            return (self.part, (start.min(end), start.max(end)));
        }
        let group = &line.groups[part.group];
        let (first, last) = (&line.parts[group.parts[0]], &line.parts[*group.parts.last().unwrap()]);
        let pulse = self.prepared.unwrap_or(theme.pulse);
        if pulse.letter && group.joining {
            // It can still be rising when a short word is over.
            let peak = first.start_s + (last.end_s() - first.start_s) * pulse.start + pulse.attack_s;
            end = end.max(peak + pulse.hold_s + pulse.settle_s);
        }
        (self.part, (first.start_s.min(part.start_s), end))
    }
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
                glyph,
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
    changes: &mut Vec<Change>,
    advance: Option<crate::animation::AdvanceTrack<'_>>,
    stale: Option<&[bool]>,
) {
    let (line, theme, phase, moment) = (frame.line, frame.theme, frame.phase, frame.moment);
    let reflow =
        frame.line_pose.width != 0. || frame.line_pose.spacing != [0.; 2] || frame.live && theme.animations.reflows();
    let count = layout.flow.len();
    let posed = frame.live && advance.is_none() && !theme.animations.letter.is_empty();
    let stale = stale.filter(|_| changes.len() == count && letters.len() == if posed { count } else { 0 });
    letters.resize(if posed { count } else { 0 }, Pose::REST);
    let dynamic = &theme.numeric.pulse;
    if !frame.live && !reflow && phase == Phase::Idle {
        changes.clear();
        return;
    }
    let fade = if phase != Phase::Live && dynamic.timeline.as_ref().is_some_and(|p| p.window().is_none()) {
        match phase {
            Phase::Exiting { since_ms, .. } => 1. - exit_fade(since_ms, moment, theme),
            _ => 0.,
        }
    } else {
        f32::from(frame.live)
    };
    let time = moment.lyric;
    changes.resize(count, Change::default());
    let live = dynamic.live();
    let has_pulse = theme.pulse.weight != 0. || theme.pulse.width != 0. || !dynamic.fields.is_empty();
    for row in layout.flow.chunk_by(|a, b| a.row == b.row && (a.y - b.y).abs() < 0.5) {
        for cell in row {
            let part = &line.parts[cell.part];
            let group = &line.groups[part.group];
            if stale.is_some_and(|stale| !stale[cell.part]) {
                continue;
            }
            let change = &mut changes[cell.draw];
            *change = Change::default();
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
                        &slot.glyph,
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
                } else if pulse.letter && !group.joining {
                    change.share = pulse.cluster(elapsed, part.duration_s, cell.map.a, cell.map.w) * fade;
                    change.extra = pulse.width * change.share;
                } else {
                    change.share = word_pulse(line, group, time, pulse) * fade;
                    if !group.joining && cell.prepared.is_some() {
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
                    change.extra *= pose.pulse_width;
                    width += pose.width;
                    spacing[0] += pose.spacing[0];
                    spacing[1] += pose.spacing[1];
                };
                if let Some((part, word, _)) = frame.poses.parts.get(cell.part) {
                    apply(word);
                    apply(part);
                }
                if let Some(letter) = letters.get_mut(cell.draw) {
                    let rect = layout.groups.get(part.group).copied().unwrap_or(slot.rect);
                    *letter = frame.letter(cell.part, &slot.glyph, style, rect, layout).unwrap_or(Pose::REST);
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
            } else if let Some(letter) = letters.get_mut(cell.draw) {
                let slot = &layout.slots[cell.slot];
                let rect = layout.groups.get(part.group).copied().unwrap_or(slot.rect);
                let own = || frame.letter(cell.part, &slot.glyph, &layout.parts[cell.part], rect, layout);
                // Joined letters stay together, whatever was drawn here before.
                *letter = if reflow { None } else { own() }.unwrap_or(Pose::REST);
            }
        }
        place(row, changes, layout.geometry.width, layout.geometry.origin_x);
    }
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
    fn word_and_syllable_indices_survive_shaping() {
        use crate::formula::{Inputs, Program};
        use crate::layout::native::Typesetter;
        use crate::model::{Lyric, LyricPart};
        let lyric = Lyric {
            words: "I Never".into(),
            duration_ms: 1200.,
            parts: Some(
                [("I ", 0., 200.), ("Ne", 200., 400.), ("ver", 600., 600.)]
                    .into_iter()
                    .map(|(words, start_time_ms, duration_ms)| LyricPart {
                        words: words.into(),
                        start_time_ms,
                        duration_ms,
                        ..Default::default()
                    })
                    .collect(),
            ),
            ..Default::default()
        };
        let mut source = crate::program::ThemeProgram::default();
        source.values.insert("--blyrics-word-pulse-scope".into(), "letter".into());
        let theme = source.theme(10.);
        let song = crate::song::build_song(&[lyric], &[], &Default::default(), &theme.settings, Default::default());
        let line = &song.lines[0];
        let mut engine = Typesetter::bundled();
        engine.measure(640., false, &song, &theme).unwrap();
        let layout = engine.take_line(0, line, &theme).unwrap();
        let mut inputs = Inputs::for_line(line, 0., 0., false, Default::default());
        assert_eq!(inputs.words, 2);
        let mut seen = Vec::new();
        for slot in &layout.slots {
            let Owner::Part(i) = slot.owner else { continue };
            if i == 0 {
                continue;
            }
            super::super::part_durations(line, i, &mut inputs);
            inputs.letter =
                super::super::letter_inputs(&theme, &inputs, &slot.glyph, &layout.parts[i], layout.groups[1]);
            let n = seen.len();
            for (name, value) in [
                ("line.words", 2),
                ("word.index", 1),
                ("word.syllables", 2),
                ("syllable.index", i - 1),
                ("word.letters", 5),
                ("syllable.letters", if i == 1 { 2 } else { 3 }),
                ("letter.index", n),
                ("letter.syllable-index", if i == 1 { n } else { n - 2 }),
                ("letter.duration", 200),
            ] {
                let program = Program::parse(&format!("formula(value number {name})")).unwrap();
                assert!(program.fixed());
                assert!((program.eval(&inputs).unwrap() - value as f32).abs() < 0.001, "{name} {n}");
            }
            seen.push(i);
        }
        assert_eq!(seen, [1, 1, 2, 2, 2]);
    }

    #[test]
    fn last_letter_finishes_on_song_time_after_focus_moves() {
        use crate::layout::native::Typesetter;
        use crate::model::{Lyric, LyricPart};
        use crate::paint::{Moment, SyncType};
        use crate::program::{Keyframe, ThemeProgram};
        let lyric = |start| Lyric {
            words: "AB".into(),
            start_time_ms: start,
            duration_ms: 1000.,
            parts: Some(vec![LyricPart {
                words: "AB".into(),
                start_time_ms: start,
                duration_ms: 1000.,
                ..Default::default()
            }]),
            ..Default::default()
        };
        let timeline = "formula(animation-timeline number syllable.elapsed 2000 div)";
        let stop = |offset: &str, weight: &str, width: &str| Keyframe {
            offset: offset.into(),
            values: [("font-weight".into(), weight.into()), ("width".into(), width.into())].into(),
        };
        for mode in ["pulse", "keyframes", "cluster"] {
            let mut source = ThemeProgram::default();
            if mode == "keyframes" {
                source.keyframes.insert(
                    "expand".into(),
                    vec![stop("from", "+0", "+0"), stop("50%", "+400", "+0.125"), stop("to", "+0", "+0")],
                );
                source.values.insert("--blyrics-letter-animation".into(), format!("expand {timeline}"));
            } else {
                for (key, value) in [
                    ("weight", "400"),
                    ("width", "0.125"),
                    ("scope", "letter"),
                    ("attack", "1s"),
                    ("hold", "0ms"),
                    ("settle", "1s"),
                    ("settle-easing", "linear"),
                ] {
                    source.values.insert(format!("--blyrics-word-pulse-{key}"), value.into());
                }
                if mode == "pulse" {
                    source.values.insert("--blyrics-word-pulse-timeline".into(), timeline.into());
                }
            }
            let theme = source.theme(10.);
            let song = crate::song::build_song(
                &[lyric(0.), lyric(1000.)],
                &[],
                &Default::default(),
                &theme.settings,
                Default::default(),
            );
            let line = &song.lines[0];
            let mut engine = Typesetter::bundled();
            engine.measure(640., false, &song, &theme).unwrap();
            let layout = engine.take_line(0, line, &theme).unwrap();
            let sample = |phase, lyric, now_ms| {
                let moment = Moment {
                    lyric,
                    now_ms,
                    frame: Default::default(),
                    sync: SyncType::Richsync,
                    distance: 1.,
                    ring_motion: 0.,
                    empty_elapsed: None,
                };
                let frame = Frame::new(line, &layout, phase, moment, &theme);
                frame.poses.changes.first().map_or((0., 0.), |c| (c.share, c.extra))
            };
            let exit = Phase::Exiting { lyric_s: 1.05, since_ms: 1000. };
            assert_eq!(sample(exit, 1.05, 1000.), sample(Phase::Live, 1.05, 1000.));
            let mid = sample(exit, 1.6, 1600.);
            assert!(mid.0 > 0. && mid.1 > 0., "{mode}: {mid:?}");
            assert_eq!(mid, sample(exit, 1.6, 9000.));
            assert_eq!(mid, sample(Phase::Idle, 1.6, 9000.));
            assert_eq!(sample(Phase::Idle, 3., 10000.), (0., 0.));
            assert_eq!(mid, sample(Phase::Idle, 1.6, 11000.));
            assert!(sample(Phase::Idle, 1.9, 12000.).0 < mid.0);
        }
    }

    #[test]
    fn joined_letters_take_no_pose_from_the_words_before_them() {
        use crate::layout::native::Typesetter;
        use crate::model::{Lyric, LyricPart};
        use crate::paint::{Moment, Poses};
        let source = crate::program::ThemeProgram::from_stylesheet(
            "@keyframes widen { from { width: 0.1; opacity: 0 } to { width: 0; opacity: 1 } }
            :root { --blyrics-letter-animation: widen 700ms; }",
        );
        let theme = source.theme(10.);
        let words = "\u{645}\u{631}\u{62d}\u{628}\u{627}".to_string();
        let part = LyricPart { words: words.clone(), duration_ms: 1000., ..Default::default() };
        let lyric = Lyric { words, duration_ms: 1000., parts: Some(vec![part]), ..Default::default() };
        let song = crate::song::build_song(&[lyric], &[], &Default::default(), &theme.settings, Default::default());
        let line = &song.lines[0];
        assert!(line.groups[0].joining);
        let mut engine = Typesetter::bundled();
        engine.measure(640., false, &song, &theme).unwrap();
        let layout = engine.take_line(0, line, &theme).unwrap();
        let moment = Moment {
            lyric: 0.2,
            now_ms: 0.,
            frame: Default::default(),
            sync: song.sync,
            distance: 0.,
            ring_motion: 0.,
            empty_elapsed: None,
        };
        let old = Pose { alpha: 0.2, ..Pose::REST };
        let last = Poses { letters: vec![old; layout.flow.len()], ..Default::default() };
        let frame = Frame::after(last, None, line, &layout, Phase::Live, moment, &theme);
        assert!(!frame.poses.letters.is_empty());
        assert!(frame.poses.letters.iter().all(|letter| *letter == Pose::REST));
    }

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
