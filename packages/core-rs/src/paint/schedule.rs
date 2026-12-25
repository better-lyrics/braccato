//! When a line being sung moves.
//!
//! Its layout, its timing and the theme fix the span of lyric time each animation on the line runs
//! over. Between those spans the line looks the same at any time, so what it drew last can stand,
//! and the frame that has to move it again is known in advance.

use super::*;

/// Taken past the end of every span, for an animation that still shows its last value there and for
/// the clocks rounding it differently.
const SETTLE_S: f32 = 0.002;
/// An animation handed over to the next one eases on the wall clock, which playback can outrun.
const FASTEST: f32 = 4.;

/// The spans a line moves in, apart and in order, in lyric seconds. `None` for a line that can move
/// at any time, as one animated by a formula over the playback time does.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Schedule(Option<Vec<(f32, f32)>>);

impl Schedule {
    fn new(mut spans: Vec<(f32, f32)>) -> Self {
        if spans.iter().any(|&(from, until)| from.is_nan() || until.is_nan()) {
            return Self(None);
        }
        spans.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        spans.dedup_by(|next, last| {
            let joined = next.0 <= last.1;
            if joined {
                last.1 = last.1.max(next.1);
            }
            joined
        });
        Self(Some(spans))
    }

    /// The span between two motions that `lyric` is in, over all of which the line looks the same.
    #[cfg(any(target_arch = "wasm32", test))]
    pub fn gap(&self, lyric: f32) -> Option<(f32, f32)> {
        let spans = self.0.as_ref()?;
        let next = spans.partition_point(|&(_, until)| until <= lyric);
        let from = if next == 0 { f32::NEG_INFINITY } else { spans[next - 1].1 };
        let until = spans.get(next).map_or(f32::INFINITY, |&(from, _)| from);
        (lyric < until).then_some((from, until))
    }
}

/// The span, as `Schedule::gap` gives, of a line at rest, which shows only whether the song has reached
/// it and whether it is over.
#[cfg(target_arch = "wasm32")]
pub(crate) fn resting_gap(line: &Line, lyric: f32) -> (f32, f32) {
    let (start, end) = (line.start_s, line.end_s());
    if lyric < start {
        (f32::NEG_INFINITY, start)
    } else if lyric < end {
        (start, end)
    } else {
        (end, f32::INFINITY)
    }
}

/// `Schedule` of a line painted live from `layout`.
pub(crate) fn schedule(line: &Line, layout: &LineLayout, theme: &Theme) -> Schedule {
    spans(line, layout, theme).map_or(Schedule(None), Schedule::new)
}

fn spans(line: &Line, layout: &LineLayout, theme: &Theme) -> Option<Vec<(f32, f32)>> {
    let tracks = &theme.animations;
    let text = &theme.typography;
    // The ring turns from before its line starts, and what these animate can follow anything.
    if (line.instrumental || line.blank) && theme.instrumental_icon == crate::theme::InstrumentalIcon::Ring
        || tracks.paint
        || !tracks.rows.is_empty()
        || tracks.follow_distance()
        || !theme.numeric.line.is_empty()
        || !theme.numeric.part.iter().all(|field| field.fixed())
        || theme.numeric.pulse.live()
        || line.parts.len() != layout.parts.len()
        || !line.duration_s.is_finite()
    {
        return None;
    }
    let mut spans = Vec::with_capacity(line.parts.len() + 4);
    let mut push = |start: f32, from: f32, until: f32| {
        if until >= from {
            spans.push((start + from, start + until + SETTLE_S));
        }
    };
    let (start, end) = (line.start_s, line.end_s());
    if line.instrumental || line.blank {
        // Its icon keeps moving until it is over, from before the start where the theme leads it in.
        let lead = if theme.animate_instrumental { 0. } else { -2. };
        push(start, theme.icon_enter_delay.min(theme.pulse_delay).min(lead), f32::INFINITY);
    }
    // The words take other colours as the line starts and as it ends.
    push(start, 0., 0.);
    push(end, 0., 0.);
    push(start, 0., theme.scale_duration_s.max(0.001));
    if !theme.reduced_motion && !(text.active_shadows.is_empty() && text.hot_shadows.is_empty()) {
        push(start, 0., theme.shadow_duration);
    }
    let mut inputs = Inputs { line_ms: line.duration_s * 1000., ..Default::default() };
    if !tracks.line.is_empty() {
        let (from, until) = tracks.line.span(&inputs, line.duration_s, 0)?;
        push(start, from, until);
    }
    let pulses = theme.pulse.weight != 0. || theme.pulse.width != 0. || !theme.numeric.pulse.fields.is_empty();
    for (index, (part, style)) in line.parts.iter().zip(&layout.parts).enumerate() {
        let theme = layout.effects.get(index).unwrap_or(theme);
        let group = &line.groups[part.group];
        let d = part.duration_s;
        if !d.is_finite() || d < 0. || !part.start_s.is_finite() {
            return None;
        }
        let (word, word_d) = part_durations(line, index, &mut inputs);
        let start = part.start_s;
        let run = if d > 0. { d } else { line.duration_s };
        push(start, 0., if swept(part) { sweep_span(theme, d) } else { theme.fade_in_s });
        if style.past_opacity != text.active_opacity {
            push(start, 0., d + theme.fade_out_s);
        }
        if style.rest != Motion::IDENTITY {
            push(start, 0., rise_span(part, theme));
        }
        if theme.animate_glow && style.glow[3] > 0. {
            push(start, 0., glow_span(part, theme));
        }
        if theme.animate_wobble && !group.long {
            push(start, 0., wobble_span(d, theme));
            push(word, 0., wobble_span(word_d, theme));
        }
        if part.expression.is_some() {
            push(start, 0., run);
        }
        if !tracks.word.is_empty() {
            let run = if word_d > 0. { word_d } else { line.duration_s };
            let (from, until) = tracks.word.span(&inputs, run, part.group)?;
            push(word, from, until);
        }
        if !tracks.syllable.is_empty() {
            let (from, until) = tracks.syllable.span(&inputs, run, index - group.parts[0])?;
            push(start, from, until);
        }
        if pulses && layout.flow.is_empty() {
            push(word, 0., word_d + theme.pulse.hold_s + theme.pulse.settle_s);
        }
        if let Some(timings) = layout.timings.get(style.timing_base..style.timing_base + style.letters as usize) {
            for (from, until) in timings.iter().filter_map(|timing| timing.span()) {
                push(start, from, until);
            }
        }
    }
    if pulses {
        for cell in &layout.flow {
            let (from, until) = cell.pulse_span(line, theme);
            push(0., from, until);
        }
    }
    if layout.timings.is_empty() && !tracks.letter.is_empty() {
        for slot in &layout.slots {
            let (Owner::Part(i), Some(letter)) = (slot.owner, slot.glyph.letter) else { continue };
            let part = &line.parts[i];
            part_durations(line, i, &mut inputs);
            let group = layout.groups.get(part.group).copied().unwrap_or(slot.rect);
            inputs.letter =
                letter_inputs(layout.effects.get(i).unwrap_or(theme), &inputs, &slot.glyph, &layout.parts[i], group);
            let run = if part.duration_s > 0. { part.duration_s } else { line.duration_s };
            let (from, until) = tracks.letter.span(&inputs, run, letter as usize)?;
            push(part.start_s, from, until);
        }
    }
    Some(spans)
}

/// How long a sweep moves for, its trail with it.
fn sweep_span(theme: &Theme, d: f32) -> f32 {
    let end = (theme.settings.swipe_duration_ratio - theme.settings.swipe_lead_ratio) * d;
    if theme.edge_color.is_some() {
        end + 12. * theme.edge_half_life_s
    } else {
        end
    }
}

/// The wall-clock seconds of a handover, in lyric time at any playback rate.
pub(crate) fn handover_s(duration_ms: f64) -> f32 {
    duration_ms as f32 * 0.001 * FASTEST
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::native::Typesetter;
    use crate::model::{Lyric, LyricPart};
    use crate::program::ThemeProgram;

    #[test]
    fn a_line_stands_between_its_spans_and_not_across_one() {
        let schedule = Schedule::new(vec![(6., 7.), (1., 2.), (1.5, 3.), (5., 5.)]);
        assert_eq!(schedule.0.as_deref(), Some(&[(1., 3.), (5., 5.), (6., 7.)][..]));
        let (start, end) = (f32::NEG_INFINITY, f32::INFINITY);
        assert_eq!(schedule.gap(0.5), Some((start, 1.)));
        assert_eq!(schedule.gap(1.), None);
        assert_eq!(schedule.gap(3.), Some((3., 5.)));
        // A change that takes no time still has to be painted.
        assert_eq!(schedule.gap(5.), Some((5., 6.)));
        assert_eq!(schedule.gap(9.), Some((7., end)));
        assert_eq!(Schedule(None).gap(0.), None);
        assert_eq!(Schedule::new(vec![]).gap(0.), Some((start, end)));
    }

    /// Paints a line all through its life, and checks that wherever the schedule lets what was
    /// painted stand, painting again would have given the very same quads.
    fn holds(values: &[(&str, &str)], frames: &str, synced: bool) -> usize {
        let mut source = ThemeProgram::from_stylesheet(frames);
        for (name, value) in values {
            source.values.insert(format!("--blyrics-{name}"), (*value).into());
        }
        let theme = source.theme(10.);
        let part = |words: &str, start_time_ms, duration_ms| LyricPart {
            words: words.into(),
            start_time_ms,
            duration_ms,
            ..Default::default()
        };
        let parts = vec![
            part("Held ", 2000., 1800.),
            part("then ", 3800., 200.),
            part("ov", 9000., 0.),
            part("er", 9300., 400.),
        ];
        let lyric = Lyric {
            words: "Held then over".into(),
            start_time_ms: 2000.,
            duration_ms: 14000.,
            parts: (!synced).then_some(parts),
            ..Default::default()
        };
        let song = crate::song::build_song(&[lyric], &[], &Default::default(), &theme.settings, Default::default());
        let line = &song.lines[0];
        let mut engine = Typesetter::bundled();
        engine.measure(640., false, &song, &theme).unwrap();
        let layout = engine.take_line(0, line, &theme).unwrap();
        let placement = super::super::tests::placement(1., 1.);
        let mut painted: Option<((f32, f32), Vec<u8>)> = None;
        let mut kept = 0;
        for tick in 0..1700 {
            let lyric = tick as f32 * 0.01;
            let moment = Moment {
                empty_elapsed: None,
                frame: crate::formula::FrameInputs { time: lyric, rate: 1., viewport: (640., 480.), velocity: 0. },
                distance: 0.,
                lyric,
                now_ms: 1e5 + lyric as f64 * 1000.,
                sync: song.sync,
                ring_motion: 0.,
            };
            let (mut quads, mut under, mut blurs) = (vec![], vec![], vec![]);
            let frame = Frame::new(line, &layout, Phase::Live, moment, &theme);
            paint_line(&mut quads, &mut under, &mut blurs, &layout, placement, frame);
            quads.append(&mut under);
            for blur in blurs {
                quads.extend(blur.quads);
            }
            let quads = bytemuck::cast_slice(&quads).to_vec();
            let gap = layout.schedule.gap(lyric);
            match &painted {
                Some((at, old)) if gap == Some(*at) => {
                    assert!(*old == quads, "{values:?} moved in {at:?}, by {lyric}");
                    kept += 1;
                }
                _ => painted = gap.map(|gap| (gap, quads)),
            }
        }
        kept
    }

    #[test]
    fn what_a_schedule_lets_stand_is_what_would_be_painted() {
        let lift = "@keyframes lift { from { transform: translateY(0) } 40% { transform: translateY(-0.2em) } to { transform: scale(1.1) } }";
        let cases: [&[(&str, &str)]; 9] = [
            &[],
            &[("animate-word-wobble", "1"), ("animate-highlight-glow", "1"), ("glow-color", "red")],
            &[(
                "letter-animation",
                "lift formula(animation-timeline number syllable.elapsed highlight.start 125 sub sub 900 div)",
            )],
            &[
                ("letter-animation", "lift 700ms ease 100ms"),
                ("letter-layers", "transform"),
                ("letter-handoff", "80ms"),
            ],
            &[
                ("syllable-animation", "formula(translate-y em 0.1 syllable.progress mul)"),
                ("word-animation", "lift 2s"),
            ],
            &[("line-animation", "lift 3s"), ("edge-color", "red"), ("edge-trail-half-life", "200ms")],
            &[("word-pulse-weight", "300"), ("word-pulse-width", "0.1"), ("word-pulse-scope", "letter")],
            &[("word-pulse-weight", "300"), ("word-pulse-width", "0.1"), ("word-past-opacity", "0.4")],
            &[
                ("word-rest-transform", "translateY(0.2em)"),
                ("scale", "0.9"),
                ("line-active-shadow", "1px 1px 4px red"),
            ],
        ];
        for case in cases {
            for synced in [false, true] {
                // From 2 s to 16 s, the words move for a second or two at a time.
                let kept = holds(case, lift, synced);
                assert!(kept > 250, "{case:?} stood for only {kept} frames");
            }
        }
    }

    #[test]
    fn a_line_that_follows_the_playback_time_never_stands() {
        let lift = "@keyframes lift { to { transform: translateY(-1em) } }";
        assert_eq!(holds(&[("letter-animation", "lift formula(animation-timeline number time sin)")], lift, false), 0);
        assert_eq!(holds(&[("line-animation", "lift formula(duration number 500 playback.rate mul)")], lift, false), 0);
        assert_eq!(holds(&[("scale", "formula(value number 1 line.progress 0.1 mul sub)")], "", false), 0);
    }
}
